import { test } from "node:test";
import assert from "node:assert/strict";
import { isFiltered, NO_FILTERS, readFilters, writeFilters } from "./filters.ts";

test("an address gives back the filters it was made from", () => {
    for (const filters of [NO_FILTERS, { q: "a&b=ü %", by: undefined }, { q: "", by: "3f/9c" }, { q: "router", by: "3f9c" }]) {
        assert.deepEqual(readFilters(writeFilters(filters)), { by: undefined, ...filters });
    }
});

test("an empty or foreign address filters nothing", () => {
    for (const search of ["", "?", "?q=&by=", "?q=%20", "?page=2"]) assert.equal(isFiltered(readFilters(search)), false, search);
    assert.equal(isFiltered(readFilters("?by=3f9c")), true);
});
