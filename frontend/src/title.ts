// A snippet without a title goes by the first part of its ID.
export const titleOf = ({ id, title }: { id: string; title?: string | null }) => title || id.slice(0, 8);
