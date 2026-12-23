const countFormat = new Intl.NumberFormat();

export function formatCount(count: number): string {
    return countFormat.format(count);
}

const megabytes = new Intl.NumberFormat(undefined, {
    style: "unit",
    unit: "megabyte",
    maximumSignificantDigits: 2,
});
const gigabytes = new Intl.NumberFormat(undefined, {
    style: "unit",
    unit: "gigabyte",
    maximumSignificantDigits: 2,
});

/** Two digits: estimate must not look exact, nor flicker while typing. */
export function formatLargeSize(bytes: number): string {
    return bytes < 1e9 ? megabytes.format(bytes / 1e6) : gigabytes.format(bytes / 1e9);
}
