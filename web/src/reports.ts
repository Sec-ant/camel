// Audit and check-terms reports saved in the project (reports/audit-*.json, reports/terms-*.json),
// turned into per-page review items with suggested translations.

export const REPORTS = "reports";

export type ReportKind = "audit" | "terms" | "layout" | "export";

/** Project-relative path of a new report, including a unique run identifier. */
export function reportPath(kind: ReportKind, date: Date): string {
  const two = (value: number): string => String(value).padStart(2, "0");
  const day = `${date.getFullYear()}${two(date.getMonth() + 1)}${two(date.getDate())}`;
  const time = `${two(date.getHours())}${two(date.getMinutes())}${two(date.getSeconds())}`;
  return `${REPORTS}/${kind}-${day}-${time}-${String(date.getMilliseconds()).padStart(3, "0")}-${crypto.randomUUID()}.json`;
}

/** The newest report of `kind` among the file names in reports/ (names sort by time). */
export function latestReport(names: readonly string[], kind: ReportKind): string | null {
  const pattern = new RegExp(`^${kind}-(\\d{8})-(\\d{6})(?:-(\\d{3})-([a-f0-9-]{36}))?\\.json$`);
  const sortKey = (name: string): string => {
    const match = pattern.exec(name)!;
    return `${match[1]}${match[2]}${match[3] ?? "000"}${match[4] ?? ""}`;
  };
  const matching = names.filter((name) => pattern.test(name)).sort((a, b) => sortKey(a).localeCompare(sortKey(b)));
  return matching.length > 0 ? `${REPORTS}/${matching.at(-1)}` : null;
}

export interface ReviewItem {
  readonly kind: "audit" | "terms";
  /** Record file name, e.g. 00010.json. */
  readonly page: string;
  readonly region: number;
  /** Source text when the report was generated. */
  readonly source: string | null;
  /** Short mono label: audit severity and category, or the term kind. */
  readonly label: string;
  readonly reason: string;
  readonly evidence: string | null;
  /** The translation the report was made against. */
  readonly translation: string | null;
  /** Replacement translation, or null when the fix needs a human. */
  readonly suggestion: string | null;
}

export interface AuditFailure {
  readonly kind: "validation" | "content_filter" | "skipped" | "transient_service";
  readonly pages: readonly string[];
  readonly error: string;
}

export interface LayoutIssue {
  readonly page: string;
  readonly kind: string;
  readonly region_id: number | null;
  readonly detail: string | null;
}

export function layoutIssues(json: string): LayoutIssue[] {
  const report = JSON.parse(json) as {
    schema_version: number;
    pages: readonly { page: string; issues: readonly Omit<LayoutIssue, "page">[] }[];
  };
  if (report.schema_version !== 1) throw new Error("Unsupported layout report version");
  return report.pages.flatMap(({ page, issues }) => issues.map((issue) => ({ ...issue, page })));
}

export function auditFailures(json: string): readonly AuditFailure[] {
  return (JSON.parse(json) as { audit_failures?: readonly AuditFailure[] }).audit_failures ?? [];
}

interface AuditIssue {
  readonly page: string;
  readonly id: number;
  readonly original_translation: string;
  readonly category: string;
  readonly severity: string;
  readonly evidence: string;
  readonly reason: string;
  readonly suggestion: string;
}

interface TermIssue {
  readonly page: string;
  readonly region_id: number;
  readonly source: string;
  readonly translation: string;
  readonly term: string;
  readonly expected_translation: string;
  readonly kind: "source_retained" | "expected_missing";
}

export function auditItems(json: string): ReviewItem[] {
  const report = JSON.parse(json) as { audit_issues?: readonly AuditIssue[]; pages?: readonly { page: string; regions: readonly { id: number; source: string }[] }[] };
  return (report.audit_issues ?? []).map((issue) => ({
    kind: "audit",
    page: issue.page,
    region: issue.id,
    source: report.pages?.find((page) => page.page === issue.page)?.regions.find((region) => region.id === issue.id)?.source ?? null,
    label: `${issue.severity} · ${issue.category}`.toUpperCase(),
    reason: issue.reason,
    evidence: issue.evidence || null,
    translation: issue.original_translation || null,
    suggestion: issue.suggestion,
  }));
}

function escapePattern(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/**
 * The translation with a source term left in it (matched case-insensitively) replaced by the
 * confirmed translation; null when the term does not appear.
 */
export function replaceRetainedTerm(translation: string, term: string, expected: string): string | null {
  const pattern = new RegExp(escapePattern(term), "giu");
  if (!pattern.test(translation)) return null;
  // A function replacement inserts `expected` literally ("$&" or "$1" are not patterns).
  return translation.replace(pattern, () => expected);
}

export function termItems(json: string): ReviewItem[] {
  const report = JSON.parse(json) as { issues?: readonly TermIssue[] };
  return (report.issues ?? []).map((issue) => ({
    kind: "terms",
    page: issue.page,
    region: issue.region_id,
    source: issue.source ?? null,
    label: issue.kind === "source_retained" ? "TERM LEFT IN SOURCE" : "TERM MISSING",
    reason:
      issue.kind === "source_retained"
        ? `"${issue.term}" is left untranslated; the confirmed translation is "${issue.expected_translation}".`
        : `"${issue.term}" should be translated as "${issue.expected_translation}".`,
    evidence: null,
    translation: issue.translation,
    suggestion:
      issue.kind === "source_retained"
        ? replaceRetainedTerm(issue.translation, issue.term, issue.expected_translation)
        : null,
  }));
}

/** Items grouped by record file name, in report order. */
export function itemsByPage(items: readonly ReviewItem[]): Map<string, ReviewItem[]> {
  const pages = new Map<string, ReviewItem[]>();
  for (const item of items) {
    const list = pages.get(item.page);
    if (list) list.push(item);
    else pages.set(item.page, [item]);
  }
  return pages;
}
