import { language, t } from "./i18n.ts";
import { LanguageSelect } from "./LanguageSelect.tsx";
// Title bar (screens, running job) and the toolbar row: page readouts, warnings, save state,
// navigation, undo/redo.

import { useEffect, useState } from "preact/hooks";
import { currentJob, jobRunning, jobVersion } from "./pipeline/jobs.ts";
import {
  type View,
  activeSession,
  doc,
  downloadProject,
  discardChanges,
  downloadChanges,
  flushFields,
  helpOpen,
  inspectorOpen,
  localChanges,
  notice,
  openPage,
  pageIndex,
  project,
  railOpen,
  redo,
  saveState,
  selectRegion,
  showInspector,
  showIssueLog,
  stepFilteredPage,
  stepPage,
  stepUnresolved,
  togglePageList,
  undo,
  view,
} from "./state.ts";

const SAVE_LABELS = {
  idle: "",
  saving: "SAVING…",
  saved: "SAVED",
  error: "NOT SAVED",
} as const;

function plural(count: number, noun: string): string {
  return language.value === "en" ? `${count} ${noun}${count === 1 ? "" : "s"}` : `${count} ${t(noun)}`;
}

function CountTag({ count, noun, short, activate }: { count: number; noun: string; short: string; activate: () => void }) {
  const label = plural(count, noun);
  return (
    <button type="button" class="button count-tag" title={label} disabled={!doc.value || saveState.value === "saving"} onClick={activate}>
      <span class="tag-long">{label}</span>
      <span class="tag-short" aria-hidden="true">{count} {t(short)}</span>
    </button>
  );
}

function ScreenLink({ target, label }: { target: View; label: string }) {
  const current = view.value === target;
  return (
    <button
      type="button"
      class="title-link"
      aria-current={current ? "page" : undefined}
      onClick={() => (view.value = current && target !== "main" ? "main" : target)}
    >
      {t(label)}
    </button>
  );
}

/** "TRANSLATE 34 / 120" while a job runs. */
function JobBadge() {
  void jobVersion.value;
  const job = currentJob.value;
  if (!job || !jobRunning()) return null;
  const { finished, total } = job.progress.units;
  return (
    <span class="title-job mono" aria-live="polite">
      {t(job.title).toUpperCase()} {finished} / {total}
    </span>
  );
}

export function TitleBar() {
  const open = project.value;
  return (
    <header class="titlebar">
      <h1 class="mono">
        Camel workbench
        {open && <span class="title-project">{open.name}</span>}
      </h1>
      <span class="title-links">
        <JobBadge />
        <LanguageSelect />
        <nav class="title-nav" aria-label={t("Screens")}>
          <ScreenLink target="main" label={open ? "Workbench" : "Projects"} />
          {open && <ScreenLink target="jobs" label="Jobs" />}
          <ScreenLink target="settings" label="Settings" />
        </nav>
        {open && <ProjectMenu />}
      </span>
    </header>
  );
}

function ProjectMenu() {
  const locationType = activeSession()?.location;
  return (
    <details class="project-menu" onBlur={(event) => {
      const menu = event.currentTarget;
      if (event.relatedTarget instanceof Node && !menu.contains(event.relatedTarget)) menu.open = false;
    }} onKeyDown={(event) => {
      if (event.key !== "Escape") return;
      event.stopPropagation();
      const menu = event.currentTarget;
      menu.open = false;
      menu.querySelector("summary")?.focus();
    }}>
      <summary>{t("Project")}</summary>
      <div class="project-actions">
        <button type="button" class="button" onClick={() => {
          if (jobRunning() && !confirm(t("A job is running. Leaving stops it; running it again resumes. Leave?"))) return;
          void flushFields().then((saved) => {
            if (saved) location.href = location.pathname;
          });
        }}>{t("Open another project")}</button>
        {locationType === "browser" && <button type="button" class="button" onClick={() => void downloadProject()}>
          {t("Download project")}
        </button>}
        {locationType === "overlay" && <>
          <button type="button" class="button" disabled={localChanges.value === 0} onClick={() => void downloadChanges()}>
            {t("Download changes (")}{localChanges.value})
          </button>
          {localChanges.value > 0 && <button type="button" class="button" onClick={() => void discardChanges()}>{t("Discard")}</button>}
        </>}
        {view.value === "main" && <button type="button" class="button" aria-expanded={helpOpen.value}
          aria-controls="shortcut-sheet" onClick={(event) => {
            helpOpen.value = !helpOpen.value;
            const menu = event.currentTarget.closest("details")!;
            menu.open = false;
            menu.querySelector("summary")?.focus();
          }}>{t("Keyboard shortcuts (?)")}</button>}
      </div>
    </details>
  );
}

export function Toolbar() {
  const current = project.value;
  const index = pageIndex.value;
  const count = current?.pages.length ?? 0;
  const summary = current?.pages[index];
  const history = doc.value?.history;
  const message = notice.value;
  const state = saveState.value;

  return (
    <div class="toolbar">
      <div class="readouts">
        <label class="readout mono">
          {t("PAGE")}<PageInput index={index} count={count} />
          <span class="dim">/ {count}</span>
        </label>
        <span class="mono dim source-name" title={summary?.source_name}>
          {summary?.source_name}
        </span>
        {summary &&
          (summary.preserve_original ? (
            <span class="tag-inverse">{t("page kept original")}</span>
          ) : (
            <>
              {summary.missing > 0 && <CountTag count={summary.missing} noun="missing translation" short="Missing translation" activate={() => {
                const region = doc.value?.regions.find((item) => !item.preserved && item.translation === null);
                if (region) void selectRegion(region.id);
              }} />}
              {summary.unresolved > 0 && (
                <CountTag count={summary.unresolved} noun="unresolved candidate" short="To review" activate={() => void stepUnresolved()} />
              )}
              {summary.issues > 0 && <CountTag count={summary.issues} noun="issue" short="Issues" activate={() => {
                void selectRegion(null).then((selected) => {
                  if (!selected) return;
                  showInspector();
                  showIssueLog.value = true;
                });
              }} />}
            </>
          ))}
        <p class="notice mono" data-tone={message?.tone} aria-live="polite">
          {message?.text}
        </p>
      </div>
      <div class="buttons">
        <span class="save-state mono" data-state={state} aria-live="polite">
          {t(SAVE_LABELS[state])}
        </span>
        <button
          type="button"
          class="button"
          aria-pressed={railOpen.value}
          onClick={togglePageList}
        >
          {t("Pages")}</button>
        <button type="button" class="button panel-toggle" aria-expanded={inspectorOpen.value}
          aria-controls="workbench-inspector" onClick={() => {
            if (inspectorOpen.value) inspectorOpen.value = false;
            else showInspector();
          }}>{t("Inspector")}</button>
        <div class="buttons joined" role="group" aria-label={t("Page navigation")}>
        <button type="button" class="button" title={t("Previous page (←)")} disabled={index <= 0} onClick={() => stepPage(-1)}>
          {t("Prev")}</button>
        <button
          type="button"
          class="button"
          title={t("Next page (→)")}
          disabled={index >= count - 1}
          onClick={() => stepPage(1)}
        >
          {t("Next")}</button>
        </div>
        <button type="button" class="button secondary-action" title={t("Previous page to do (⇧←)")} onClick={() => stepFilteredPage(-1)}>
          {t("Prev to-do")}</button>
        <button type="button" class="button secondary-action" title={t("Next page to do (⇧→)")} onClick={() => stepFilteredPage(1)}>
          {t("Next to-do")}</button>
        <button type="button" class="button" title={t("Undo (⌘Z)")} disabled={!history?.undo} onClick={() => void undo()}>
          {t("Undo")}</button>
        <button type="button" class="button" title={t("Redo (⇧⌘Z)")} disabled={!history?.redo} onClick={() => void redo()}>
          {t("Redo")}</button>
      </div>
    </div>
  );
}

function PageInput({ index, count }: { index: number; count: number }) {
  const [value, setValue] = useState(String(index + 1));
  useEffect(() => setValue(String(index + 1)), [index]);
  const go = (): void => {
    const target = Number.parseInt(value, 10);
    if (Number.isInteger(target) && target >= 1 && target <= count) void openPage(target - 1);
    else setValue(String(index + 1));
  };
  return (
    <input
      class="page-input mono"
      type="text"
      inputMode="numeric"
      aria-label={t("Page number")}
      value={value}
      size={4}
      onInput={(event) => setValue((event.currentTarget as HTMLInputElement).value)}
      onKeyDown={(event) => {
        if (event.isComposing || event.keyCode === 229) return;
        if (event.key === "Enter") {
          go();
          (event.currentTarget as HTMLInputElement).blur();
        } else if (event.key === "Escape") {
          setValue(String(index + 1));
          (event.currentTarget as HTMLInputElement).blur();
        }
      }}
      onBlur={go}
      onFocus={(event) => (event.currentTarget as HTMLInputElement).select()}
    />
  );
}
