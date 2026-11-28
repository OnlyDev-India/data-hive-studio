import { ShieldAlert } from "lucide-react";
import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/shared/components/ui";

/** The one time confirm before a Production labeled connection sends rows
 *  (spec 0026 AC-12, spec 0031 AC-3). It names the provider the rows go to.
 *  Cancel leaves the level unchanged. */
export function AiProductionConfirm({
  open,
  provider,
  onCancel,
  onAllow,
}: {
  open: boolean;
  /** The default provider's label, or null when none is set. */
  provider: string | null;
  onCancel: () => void;
  onAllow: () => void;
}) {
  const name = provider ?? "your AI provider";
  return (
    <Dialog open={open} onOpenChange={(o) => !o && onCancel()}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <ShieldAlert className="text-warning-dark size-4" />
            Send production rows to {name}?
          </DialogTitle>
          <DialogDescription>
            This connection is labeled Production. With Schema and results, the
            assistant can run read queries and up to 50 rows from each one are
            sent to {name}. You take responsibility for any regulated data in
            those rows.
          </DialogDescription>
        </DialogHeader>
        <DialogFooter>
          <Button variant="outline" onClick={onCancel}>
            Cancel
          </Button>
          <Button variant="destructive" onClick={onAllow}>
            Allow results
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
