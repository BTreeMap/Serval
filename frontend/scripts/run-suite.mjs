// `node --test` exits 0 when it finds no test, so renamed folder would pass every gate. This fails.

import { globSync } from "node:fs";
import { spawnSync } from "node:child_process";

const files = globSync("src/**/*.test.ts");

if (files.length === 0) {
    console.error(
        "test discovery found no src/**/*.test.ts files — refusing to pass vacuously.",
    );
    process.exit(1);
}

const { status, error } = spawnSync(process.execPath, ["--test"], { stdio: "inherit" });

if (error) {
    console.error(`failed to start the test runner: ${error.message}`);
    process.exit(1);
}

process.exit(status ?? 1);
