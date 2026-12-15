/**
 * OPTIONAL, UNEXECUTED Office.js acceptance harness for docs/EXCEL-ACCEPTANCE.md.
 *
 * This file is intentionally not wired into CI: Teburu has no real Excel/Office.js
 * environment in its development loop. Run it only in a disposable Excel host
 * against a copy of a checked-in fixture with macros disabled. Never load
 * untrusted wild workbooks with macros enabled, and never treat a local run as
 * Excel-validated until the result is reviewed and recorded in
 * docs/UNVERIFIED-PARITY.md + docs/EXCEL-ACCEPTANCE.md.
 *
 * Office.js does not expose a filesystem, so the task pane passes fixture bytes
 * as base64 (for example from a local file input) to `openAndCheck`.
 */

declare const Excel: {
  createWorkbook(base64: string): unknown;
  run<T>(batch: (context: unknown) => Promise<T>): Promise<T>;
};

export interface AcceptanceCaseResult {
  fixture: string;
  opened: boolean;
  sheets: string[];
  error?: string;
  warnings: string[];
  executedInExcel: true;
  excelValidated: false;
}

/**
 * Opens a fixture in the current Office.js host and collects basic worksheet
 * names. The caller must inspect the workbook visually / via Office.js for the
 * checklist items in docs/EXCEL-ACCEPTANCE.md and record evidence separately.
 */
export async function openAndCheck(
  fixtureName: string,
  fixtureBase64: string,
): Promise<AcceptanceCaseResult> {
  if (typeof Excel === 'undefined') {
    throw new Error(
      'Office.js Excel host required; this harness is intentionally unexecuted in CI.',
    );
  }
  const result: AcceptanceCaseResult = {
    fixture: fixtureName,
    opened: false,
    sheets: [],
    warnings: [],
    executedInExcel: true,
    excelValidated: false,
  };
  try {
    const workbook = Excel.createWorkbook(fixtureBase64);
    const sheets = await Excel.run(async (context) => {
      // Host-specific activation/load: keep this generic so the harness can be
      // adapted to the task pane / Script Lab host without embedding secrets.
      const anyContext = context as {
        workbook?: { worksheets?: { load?: () => void; items?: Array<{ name: string }> } };
      };
      anyContext.workbook?.worksheets?.load?.();
      return (anyContext.workbook?.worksheets?.items ?? []).map((sheet) => sheet.name);
    });
    result.sheets = sheets;
    result.opened = true;
    // Caller must inspect `workbook` in the host; this function deliberately
    // does not auto-run macros or mark Excel validation complete.
    void workbook;
  } catch (error) {
    result.error = error instanceof Error ? error.message : String(error);
  }
  return result;
}
