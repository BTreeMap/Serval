export const titleOf = ({ id, title }: { id: string; title?: string | null }) => title || id.slice(0, 8);
