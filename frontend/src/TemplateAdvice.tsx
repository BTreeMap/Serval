import { useMemo } from "react";
import { Banner } from "./ui";
import { formatCount, formatLargeSize } from "./lib/format";
import { templateCost } from "./lib/template-cost";

/** Advice, never a gate: says when a template repeats one placeholder so often
 *  that a short request can ask for a very large response. Submitting stays
 *  exactly as it is.
 *
 *  Goes after a form, so that its arrival moves no control, and takes the `id`
 *  that the text field names in `aria-describedby`. */
export function TemplateAdvice({ id, text }: { id: string; text: string }) {
  const cost = useMemo(() => templateCost(text), [text]);
  return (
    <>
      {/* Always mounted, and free of the numbers, so it speaks once per key
          and not on every keystroke. */}
      <p role="status" className="sr-only">
        {cost && `Note below the form: the placeholder ${cost.key.slice(0, 40)} is repeated many times.`}
      </p>
      {cost && (
        <div id={id} className="mt-4">
          <Banner tone="advice">
            <p className="flex gap-1 font-medium">
              <code className="truncate">{`{{${cost.key}}}`}</code>
              <span className="shrink-0">appears {formatCount(cost.count)} times</span>
            </p>
            <p className="mt-1 text-ink-soft">
              Each one is filled with the value from the link. A link can hold about 16 KB, so one
              response could reach {formatLargeSize(cost.largestResponse)}. That is fine if you
              expect it.
            </p>
          </Banner>
        </div>
      )}
    </>
  );
}
