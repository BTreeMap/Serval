import { test } from "node:test";
import assert from "node:assert/strict";
import { CONTENT_TYPES, kindOf, nameOf } from "./kinds.ts";

test("the content type decides, whatever its parameters and case", () => {
    for (const [type, kind] of [
        ["application/json", "json"],
        ["Application/JSON; charset=utf-8", "json"],
        ["application/geo+json", "json"],
        ["application/xhtml+xml", "markup"],
        ["image/svg+xml", "image"],
        ["application/x-sh", "shell"],
    ]) {
        assert.equal(kindOf(type, "notes.md"), kind, type);
    }
});

test("plain text and unknown types go by the title's extension", () => {
    assert.equal(kindOf("text/plain; charset=utf-8", "deploy.sh"), "shell");
    assert.equal(kindOf("application/octet-stream", " Compose.YML "), "config");
    assert.equal(kindOf("text/plain", "shell setup"), "text");
    assert.equal(kindOf("text/plain", "constructor.constructor"), "text");
    assert.equal(kindOf("text/plain", null), "text");
    assert.equal(kindOf("", undefined), "text");
});

test("a listed type shows its name, any other shows itself", () => {
    assert.equal(nameOf(CONTENT_TYPES[0].type), "Plain text");
    assert.equal(nameOf("text/x-rust"), "text/x-rust");
});
