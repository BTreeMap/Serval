// Rendering of counts and sizes. Formatters are constructed once.

const countFormat = new Intl.NumberFormat();

/** Render a whole number with the locale's digit grouping. */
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

/** Render a size of about a megabyte or more, to two digits: an estimate
 *  should not look exact, nor change with every keystroke. */
export function formatLargeSize(bytes: number): string {
    return bytes < 1e9 ? megabytes.format(bytes / 1e6) : gigabytes.format(bytes / 1e9);
}
