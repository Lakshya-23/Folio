"use client";

import { useRouter } from "next/navigation";
import { useState } from "react";
import { toast } from "sonner";

import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Field, FieldDescription, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { post } from "@/lib/api";

export function NewSessionDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const router = useRouter();
  const [title, setTitle] = useState("");
  const [id, setId] = useState("");
  const [busy, setBusy] = useState(false);
  async function create(e: React.FormEvent) {
    e.preventDefault();
    setBusy(true);
    try {
      const r = await post<{ id: string }>("/v1/sessions", { id: id.trim() || undefined, title: title.trim() || undefined });
      toast.success(`Session ${r.id} created`);
      onOpenChange(false);
      setTitle("");
      setId("");
      router.push(`/s/${encodeURIComponent(r.id)}/graph`);
    } catch (err) {
      toast.error((err as Error).message);
    } finally {
      setBusy(false);
    }
  }
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent>
        <form onSubmit={create} className="flex flex-col gap-4">
          <DialogHeader>
            <DialogTitle>New session</DialogTitle>
            <DialogDescription>
              A session is one memory namespace: its events, facts, rules, derived values and agent runs.
            </DialogDescription>
          </DialogHeader>
          <FieldGroup>
            <Field>
              <FieldLabel htmlFor="ns-title">Title</FieldLabel>
              <Input id="ns-title" value={title} onChange={(e) => setTitle(e.target.value)} placeholder="Q3 vendor review" />
            </Field>
            <Field>
              <FieldLabel htmlFor="ns-id">Id</FieldLabel>
              <Input id="ns-id" value={id} onChange={(e) => setId(e.target.value)} placeholder="vendor-review" />
              <FieldDescription>Letters, digits and dashes. Leave empty for a generated id.</FieldDescription>
            </Field>
          </FieldGroup>
          <DialogFooter>
            <Button type="submit" disabled={busy}>
              Create session
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
