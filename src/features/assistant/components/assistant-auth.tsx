import { useState } from "react";
import { Copy, KeyRound, Loader2, RotateCw } from "lucide-react";
import type { AgentStatus } from "@/shared/store/assistant";
import { Button } from "@/shared/components/ui";

/** Sign in for an installed agent that isn't signed in (AC-17): a button per
 *  ACP method it offers, else the terminal command that signs it in, with
 *  Try again. */
export function AssistantAuth({
  label,
  auth,
  onAuthenticate,
}: {
  label: string;
  auth: NonNullable<AgentStatus["auth"]>;
  onAuthenticate: (methodId?: string) => Promise<string | null>;
}) {
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);

  async function go(methodId?: string) {
    setBusy(methodId ?? "retry");
    setError(null);
    const code = await onAuthenticate(methodId);
    setBusy(null);
    if (code) setError(`Couldn't sign in (${code}).`);
  }

  return (
    <div className="bg-muted/50 rounded-surface flex flex-col gap-2.5 border p-3">
      <div className="text-small text-foreground flex items-center gap-2 font-medium">
        <KeyRound className="size-4" />
        Sign in to {label}
      </div>
      {auth.methods.length > 0 ? (
        <>
          <p className="text-small text-muted-foreground">
            {label} needs you to sign in before it can answer. Your question
            runs once you are in.
          </p>
          <div className="flex flex-wrap gap-1.5">
            {auth.methods.map((m) => (
              <Button
                key={m.id}
                size="sm"
                variant="outline"
                disabled={busy !== null}
                title={m.description}
                onClick={() => void go(m.id)}
              >
                {busy === m.id && <Loader2 className="size-3.5 animate-spin" />}
                {m.name}
              </Button>
            ))}
          </div>
        </>
      ) : (
        <>
          <p className="text-small text-muted-foreground">
            Sign in from a terminal, then try again.
          </p>
          {auth.command && (
            <div className="bg-background rounded-control flex items-center gap-2 border px-2 py-1">
              <code className="text-small text-foreground flex-1 font-mono">
                {auth.command}
              </code>
              <Button
                variant="ghost"
                size="iconXs"
                aria-label="Copy command"
                title={copied ? "Copied" : "Copy command"}
                onClick={() => {
                  void navigator.clipboard.writeText(auth.command ?? "");
                  setCopied(true);
                }}
              >
                <Copy className="size-3.5" />
              </Button>
            </div>
          )}
          <div>
            <Button
              size="sm"
              variant="outline"
              disabled={busy !== null}
              onClick={() => void go()}
            >
              {busy ? (
                <Loader2 className="size-3.5 animate-spin" />
              ) : (
                <RotateCw className="size-3.5" />
              )}
              Try again
            </Button>
          </div>
        </>
      )}
      {error && (
        <p role="alert" className="text-small text-destructive">
          {error}
        </p>
      )}
    </div>
  );
}
