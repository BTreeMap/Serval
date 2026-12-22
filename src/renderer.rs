//! Tolerant `{{variable}}` substitution.
//!
//! A placeholder is `{{`, one or more of `[a-zA-Z0-9_]`, then `}}`. A
//! placeholder whose key the query does not supply stays as written.
//!
//! A template is compiled once, when its snippet enters the cache. Rendering
//! then never scans or copies literal text: with `Q` query bytes, `K` distinct
//! keys and `P` placeholders it costs `O(Q log K + P)` and yields slices of the
//! source and of the decoded values. Its length alone costs `O(K)`.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;

use memchr::memmem::Finder;

static OPENER: LazyLock<Finder<'static>> = LazyLock::new(|| Finder::new(b"{{"));

#[derive(Debug)]
struct Placeholder {
    /// Byte range of the whole `{{key}}` in the source.
    span: Range<u32>,
    /// Index into [`Template::keys`].
    key: u32,
}

/// One distinct key of a template.
#[derive(Debug)]
struct Key {
    /// Byte range of the key text in the source.
    name: Range<u32>,
    /// How many placeholders name it.
    repeats: u32,
}

/// The placeholders of one source text. Offsets refer to that text, so a
/// template must only be used with the source it was compiled from.
#[derive(Debug, Default)]
pub struct Template {
    placeholders: Box<[Placeholder]>,
    /// Distinct keys, sorted by key text.
    keys: Box<[Key]>,
}

/// One decoded value per distinct key of a template, `None` where the query
/// does not name the key.
#[derive(Default)]
pub struct Values<'q>(Vec<Option<Cow<'q, str>>>);

/// A place in the rendered output. Copy it to come back to that place.
#[derive(Clone, Copy, Debug, Default)]
pub struct Cursor {
    /// The placeholder to look at next.
    placeholder: usize,
    /// How far the source is consumed.
    source: usize,
}

#[inline]
fn is_key_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

impl Template {
    /// Find every placeholder in `source`. One forward pass, worst case
    /// `O(N)`: a failed candidate advances past its first `{`, so the opener
    /// inside `{{{key}}` is still found, and no byte is validated twice.
    #[must_use]
    pub fn compile(source: &str) -> Self {
        let bytes = source.as_bytes();
        if u32::try_from(bytes.len()).is_err() {
            return Self::default();
        }
        let mut found: Vec<(Range<u32>, Range<u32>)> = Vec::new();
        let mut cursor = 0;
        while let Some(relative) = OPENER.find(&bytes[cursor..]) {
            let opener = cursor + relative;
            let key_start = opener + 2;
            let mut key_end = key_start;
            while key_end < bytes.len() && is_key_byte(bytes[key_end]) {
                key_end += 1;
            }
            let valid = key_end > key_start && bytes[key_end..].starts_with(b"}}");
            if !valid {
                cursor = opener + 1;
                continue;
            }
            cursor = key_end + 2;
            found.push((
                opener as u32..cursor as u32,
                key_start as u32..key_end as u32,
            ));
        }

        let text = |range: &Range<u32>| &source[range.start as usize..range.end as usize];
        let mut keys: Vec<Key> = Vec::new();
        let mut first_seen: HashMap<&str, u32> = HashMap::new();
        let mut key_of: Vec<u32> = Vec::with_capacity(found.len());
        for (_, key) in &found {
            let index = *first_seen.entry(text(key)).or_insert_with(|| {
                keys.push(Key {
                    name: key.clone(),
                    repeats: 0,
                });
                keys.len() as u32 - 1
            });
            keys[index as usize].repeats += 1;
            key_of.push(index);
        }
        let mut order: Vec<u32> = (0..keys.len() as u32).collect();
        order.sort_unstable_by_key(|&i| text(&keys[i as usize].name));
        let mut rank = vec![0u32; keys.len()];
        for (position, &original) in order.iter().enumerate() {
            rank[original as usize] = position as u32;
        }
        keys.sort_unstable_by_key(|key| text(&key.name));

        Self {
            placeholders: found
                .into_iter()
                .zip(key_of)
                .map(|((span, _), key)| Placeholder {
                    span,
                    key: rank[key as usize],
                })
                .collect(),
            keys: keys.into_boxed_slice(),
        }
    }

    /// Whether the source has no placeholder, so no query can change it.
    #[must_use]
    pub fn is_static(&self) -> bool {
        self.placeholders.is_empty()
    }

    /// Heap bytes held, for cache accounting.
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        std::mem::size_of_val(&*self.placeholders) + std::mem::size_of_val(&*self.keys)
    }

    /// Decode `query` and keep the values this template's keys ask for. A
    /// repeated key takes its last value.
    #[must_use]
    pub fn resolve<'q>(&self, source: &str, query: &'q str) -> Values<'q> {
        let mut values = vec![None; self.keys.len()];
        if !values.is_empty() {
            for pair in query.split('&').filter(|pair| !pair.is_empty()) {
                // A pair without escapes is its own decoding, so it is
                // borrowed. Any other goes through `form_urlencoded`.
                let escaped = pair.bytes().any(|byte| byte == b'%' || byte == b'+');
                let (key, value) = if escaped {
                    let Some(decoded) = form_urlencoded::parse(pair.as_bytes()).next() else {
                        continue;
                    };
                    decoded
                } else {
                    let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                    (Cow::Borrowed(key), Cow::Borrowed(value))
                };
                let found = self.keys.binary_search_by(|Key { name, .. }| {
                    source[name.start as usize..name.end as usize].cmp(&*key)
                });
                if let Ok(index) = found {
                    values[index] = Some(value);
                }
            }
        }
        Values(values)
    }

    /// Length of the rendered output, from the keys alone: each supplied value
    /// takes the place of every `{{key}}` that names it.
    #[must_use]
    pub fn rendered_len(&self, source: &str, values: &Values<'_>) -> usize {
        let (mut added, mut removed) = (0, 0);
        for (key, value) in self.keys.iter().zip(&values.0) {
            if let Some(value) = value {
                let repeats = key.repeats as usize;
                added += repeats * value.len();
                removed += repeats * (key.name.len() + "{{}}".len());
            }
        }
        source.len() + added - removed
    }

    /// The most pieces the output can have: a value per placeholder and the
    /// literal spans around them.
    #[must_use]
    pub fn max_pieces(&self) -> usize {
        2 * self.placeholders.len() + 1
    }

    /// The next piece of the rendered output after `cursor`: a literal span of
    /// `source` or a supplied value, never empty. `None` at the end. With no
    /// value supplied the only piece is `source` whole.
    #[inline]
    pub fn next_piece<'a>(
        &self,
        source: &'a str,
        values: &'a Values<'_>,
        cursor: &mut Cursor,
    ) -> Option<&'a [u8]> {
        let bytes = source.as_bytes();
        while let Some(placeholder) = self.placeholders.get(cursor.placeholder) {
            let Some(value) = &values.0[placeholder.key as usize] else {
                cursor.placeholder += 1;
                continue;
            };
            let start = placeholder.span.start as usize;
            if cursor.source < start {
                let literal = &bytes[cursor.source..start];
                cursor.source = start;
                return Some(literal);
            }
            cursor.source = placeholder.span.end as usize;
            cursor.placeholder += 1;
            if !value.is_empty() {
                return Some(value.as_bytes());
            }
        }
        let rest = &bytes[cursor.source..];
        cursor.source = bytes.len();
        (!rest.is_empty()).then_some(rest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Render through the public path. The flag says whether the output is the
    /// source itself, untouched.
    fn render_query(source: &str, query: &str) -> (String, bool) {
        let template = Template::compile(source);
        let values = template.resolve(source, query);
        let mut cursor = Cursor::default();
        let pieces: Vec<&[u8]> =
            std::iter::from_fn(|| template.next_piece(source, &values, &mut cursor)).collect();
        let untouched = pieces.len() <= 1 && pieces.iter().all(|p| p.len() == source.len());
        let out = String::from_utf8(pieces.concat()).unwrap();
        assert_eq!(template.rendered_len(source, &values), out.len());
        assert!(pieces.len() <= template.max_pieces());
        (out, untouched)
    }

    fn render(source: &str, pairs: &[(&str, &str)]) -> (String, bool) {
        let query: String = form_urlencoded::Serializer::new(String::new())
            .extend_pairs(pairs)
            .finish();
        render_query(source, &query)
    }

    /// The dashboard counts placeholders by itself. One file holds both to the
    /// same grammar.
    #[test]
    fn reads_placeholders_as_the_dashboard_does() {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Case {
            text: String,
            most_repeats: usize,
        }
        let cases: Vec<Case> =
            serde_json::from_str(include_str!("../frontend/src/lib/placeholder-cases.json"))
                .unwrap();
        assert!(!cases.is_empty());
        for Case { text, most_repeats } in cases {
            let template = Template::compile(&text);
            let most = template.keys.iter().map(|key| key.repeats).max();
            assert_eq!(most.unwrap_or(0) as usize, most_repeats, "{text:?}");
        }
    }

    #[test]
    fn substitutes_known_keys() {
        assert_eq!(render("port={{port}}", &[("port", "8080")]).0, "port=8080");
    }

    #[test]
    fn leaves_unknown_keys_literal() {
        let (out, _) = render("{{uuid}} on {{port}}", &[("port", "8080")]);
        assert_eq!(out, "{{uuid}} on 8080");
    }

    #[test]
    fn empty_variables_leave_template_intact() {
        assert_eq!(render("{{a}}{{b}}", &[]), ("{{a}}{{b}}".to_owned(), true));
    }

    #[test]
    fn ignores_malformed_placeholders() {
        let (out, _) = render("{{ not-a-key }}", &[("not", "x")]);
        assert_eq!(out, "{{ not-a-key }}");
    }

    #[test]
    fn handles_adjacent_and_repeated_keys() {
        let (out, _) = render("{{x}}{{x}}-{{y}}", &[("x", "1"), ("y", "2")]);
        assert_eq!(out, "11-2");
    }

    #[test]
    fn passes_through_text_without_placeholders() {
        let source = "plain text, no braces";
        assert!(Template::compile(source).is_static());
        assert_eq!(render(source, &[("x", "1")]), (source.to_owned(), true));
    }

    #[test]
    fn decodes_values_and_takes_the_last_of_a_repeated_key() {
        let (out, _) = render_query(
            "{{name}} on {{port}}",
            "port=8080&name=hello%20world&port=9090",
        );
        assert_eq!(out, "hello world on 9090");
    }

    #[test]
    fn output_is_the_source_unless_a_key_is_supplied() {
        for source in [
            "plain",
            "{{unknown}}",
            "{{}}",
            "{{unclosed",
            "{{bad-key}}",
            "{{ space }}",
            "{{café}}",
        ] {
            let (out, untouched) = render(source, &[("known", "value")]);
            assert!(untouched && out == source, "{source:?}");
        }
        assert_eq!(
            render("{{known}}", &[("known", "value")]),
            ("value".to_owned(), false)
        );
    }

    #[test]
    fn preserves_malformed_and_overlapping_braces() {
        let cases = [
            ("", ""),
            ("{", "{"),
            ("{{", "{{"),
            ("{{}}", "{{}}"),
            ("{{x", "{{x"),
            ("{{x}", "{{x}"),
            ("{{bad-key}}", "{{bad-key}}"),
            ("{{{x}}", "{1"),
            ("{{{{x}}", "{{1"),
            ("{{x}}}", "1}"),
            ("{{x}}{{x}}", "11"),
        ];
        for (source, expected) in cases {
            assert_eq!(
                render(source, &[("x", "1")]).0,
                expected,
                "input {source:?}"
            );
        }
    }

    #[test]
    fn accepts_every_key_character_and_preserves_unicode_text() {
        let (out, _) = render("π={{_Az09_}} 世界", &[("_Az09_", "✓")]);
        assert_eq!(out, "π=✓ 世界");
    }

    #[test]
    fn mixed_unknown_and_known_placeholders_preserve_literal_spans() {
        let (out, _) = render(
            "a{{missing}}b{{x}}c{{unknown}}d{{y}}e",
            &[("x", "1"), ("y", "2")],
        );
        assert_eq!(out, "a{{missing}}b1c{{unknown}}d2e");
    }

    #[test]
    fn handles_empty_and_encoded_values() {
        let (out, _) = render_query("{{path}}/{{empty}}/{{missing}}", "path=a%2Fb&empty=");
        assert_eq!(out, "a/b//{{missing}}");
        assert!(render_query("{{missing}}", "").1);
    }

    #[test]
    fn long_malformed_input_is_preserved() {
        let source = format!("{{{{{}-not-a-key}}}}", "a".repeat(100_000));
        assert!(Template::compile(&source).is_static());
        assert_eq!(render(&source, &[("a", "x")]), (source.clone(), true));
    }

    #[test]
    fn many_keys_resolve_through_the_sorted_index() {
        let source: String = (0..200).rev().map(|i| format!("{{{{k{i}}}}},")).collect();
        let pairs: Vec<(String, String)> =
            (0..200).map(|i| (format!("k{i}"), i.to_string())).collect();
        let pairs: Vec<(&str, &str)> = pairs
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let expected: String = (0..200).rev().map(|i| format!("{i},")).collect();
        assert_eq!(render(&source, &pairs).0, expected);
    }
}
