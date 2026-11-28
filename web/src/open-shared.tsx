import type { ComponentChildren } from "preact";
import { t } from "./i18n.ts";
import type { ComicChoice } from "./storage/files.ts";

export type Check = { readonly state: "idle" | "checking" | "ok" } | { readonly state: "error"; readonly message: string };

export function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export function comicName(choice: ComicChoice): string {
  return choice.comic.kind === "archive" ? choice.comic.file.name : `${choice.comic.name}/`;
}

export function Slot(props: {
  number: number;
  title: string;
  note: string;
  check: Check;
  status: string | null | false;
  warning?: string | null;
  children: ComponentChildren;
}) {
  const { check } = props;
  return (
    <div class="slot">
      <span class="mono slot-number">{props.number}</span>
      <div class="slot-body">
        <h3>{props.title}</h3>
        <p class="helper">{t(props.note)}</p>
        {check.state === "checking" && <p class="mono">{t("Checking…")}</p>}
        {check.state === "error" && <p class="alert slot-alert">{t(check.message)}</p>}
        {check.state === "ok" && props.status && <p class="mono">{props.status}</p>}
        {check.state !== "error" && props.warning && <p class="helper">{t(props.warning)}</p>}
      </div>
      <div class="buttons">{props.children}</div>
    </div>
  );
}
