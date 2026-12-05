export const ageDays = (iso: string) =>
  Math.max(0, Math.floor((Date.now() - new Date(iso).getTime()) / 86_400_000));

export const relativeDays = (iso: string) => {
  const days = ageDays(iso);
  if (days === 0) return "today";
  if (days === 1) return "1 day ago";
  if (days < 30) return `${days} days ago`;
  if (days < 365) return `${Math.floor(days / 30)} months ago`;
  return `${Math.floor(days / 365)} years ago`;
};

export const roleTone = (role: string): "ok" | "info" | "muted" =>
  role.toLowerCase() === "owner" ? "ok" : role.toLowerCase() === "admin" ? "info" : "muted";
