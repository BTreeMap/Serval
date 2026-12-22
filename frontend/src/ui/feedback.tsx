import { AlertTriangle, CircleCheck, Info, LoaderCircle } from "./icons";

type Tone = "error" | "success" | "info" | "advice";

/** `role` decides whether a screen reader speaks the banner unasked. `advice`
 *  stays up and changes while the user types, so it is a plain `note`: whoever
 *  shows one announces it once, separately. */
const toneStyles: Record<
    Tone,
    { wrap: string; icon: React.ComponentType<{ className?: string }>; role: "alert" | "status" | "note" }
> = {
    error: {
        wrap: "border-clay/30 bg-clay/10 text-clay",
        icon: AlertTriangle,
        role: "alert",
    },
    success: {
        wrap: "border-success/30 bg-success/10 text-success",
        icon: CircleCheck,
        role: "status",
    },
    info: {
        wrap: "border-wisteria/30 bg-wisteria/10 text-wisteria-deep",
        icon: Info,
        role: "status",
    },
    advice: {
        wrap: "border-ochre/30 bg-ochre/10 text-ochre",
        icon: Info,
        role: "note",
    },
};

/** An inline feedback banner for errors, successes, notices and advice. */
export function Banner({
    tone = "info",
    children,
}: {
    tone?: Tone;
    children: React.ReactNode;
}) {
    const { wrap, icon: Icon, role } = toneStyles[tone];
    return (
        <div
            role={role}
            className={`flex items-start gap-3 rounded-lg border px-4 py-3 text-sm ${wrap}`}
        >
            <Icon className="mt-0.5 h-4 w-4 shrink-0" />
            <div className="min-w-0 flex-1">{children}</div>
        </div>
    );
}

/** A spinning loader, sized via `className`. */
export function Spinner({ className = "h-5 w-5" }: { className?: string }) {
    return (
        <LoaderCircle
            className={`animate-spin text-ink-faint ${className}`}
            aria-hidden
        />
    );
}

/** A centered loading state with spinner and label, for full-section waits. */
export function Loading({ label = "Loading…" }: { label?: string }) {
    return (
        <div className="flex items-center gap-2 text-sm text-ink-soft" role="status">
            <Spinner className="h-4 w-4" />
            <span>{label}</span>
        </div>
    );
}

/** A neutral shimmer placeholder used while content loads. */
export function Skeleton({ className = "" }: { className?: string }) {
    return (
        <div
            className={`animate-pulse rounded-md bg-line/70 ${className}`}
            aria-hidden
        />
    );
}

/** A centered empty-state with an icon, message and optional action. */
export function EmptyState({
    icon: Icon,
    title,
    description,
    action,
}: {
    icon: React.ComponentType<{ className?: string }>;
    title: string;
    description?: string;
    action?: React.ReactNode;
}) {
    return (
        <div className="flex flex-col items-center gap-2 rounded-2xl border border-dashed border-line bg-surface/50 px-6 py-12 text-center">
            <Icon className="h-8 w-8 text-ink-faint" />
            <p className="text-sm font-medium text-ink">{title}</p>
            {description && <p className="max-w-sm text-sm text-ink-soft">{description}</p>}
            {action && <div className="mt-2">{action}</div>}
        </div>
    );
}
