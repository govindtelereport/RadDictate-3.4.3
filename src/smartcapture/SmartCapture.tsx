import React, { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { commands, TemplateBody } from "@/bindings";
import { X, Trash2, RefreshCw, Copy, FolderOpen, Sparkles, ListPlus } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useSettings } from "../hooks/useSettings";

const AUTO_TEMPLATE = "(auto)";
const NO_TEMPLATE = "(none)";
const NO_CHOICE = "(choose)";

/** Unicode word characters: letters, numbers and the underscore. Dictation
 * is not ASCII: anatomy and units must not glue to neighbours. */
const isWordChar = (ch: string) => /[\p{L}\p{N}_]/u.test(ch);
/** A closing boundary: a following word gets a separating space. Sentence
 * punctuation, closing brackets and closing quotes. An opening quote or
 * bracket is NOT a word end (M7). */
const isClosingBoundary = (ch: string) => /[)\]}.,;:!?%°…’”]/u.test(ch);

/** Does the text before the insertion point end in something a word can
 * glue to? Word characters and closing punctuation both qualify. */
const endsInWordish = (text: string) => {
  // Indexed access, not Array.prototype.at(): the project's tsconfig lib is
  // ES2020 and CI's `tsc` rejects `at` as TS2550.
  const chars = Array.from(text);
  const last = chars[chars.length - 1];
  return last !== undefined && (isWordChar(last) || isClosingBoundary(last));
};
/** Does the inserted text start a word? */
const startsInWord = (text: string) => {
  const first = Array.from(text)[0];
  return first !== undefined && isWordChar(first);
};

const SmartCapture: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting } = useSettings();
  const clearAfterInsert = () => getSetting("smart_capture_clear_after_insert") === true;
  const [text, setText] = useState("");
  const textRef = useRef("");
  const [pendingFinal, setPendingFinal] = useState<string | null>(null);
  const [pendingReport, setPendingReport] = useState<{
    report: string;
    findings: string;
    warnings: string[];
  } | null>(null);
  const dirtyRef = useRef(false);
  const [opacity, setOpacity] = useState(94);
  const [phase, setPhase] = useState<"ready" | "recording" | "finalizing">("ready");

  // Where dictation lands: the box's own cursor, so anything already in the
  // box accumulates and new dictations can be inserted between words or
  // lines by placing the cursor there first.
  const caretRef = useRef(0);
  // The anchored segment of the current dictation: everything before and
  // after the cursor when the microphone went on.
  const sessionBeforeRef = useRef("");
  const sessionAfterRef = useRef("");
  // The dictation session generation (A6): every smartcapture-start bumps
  // it, and async completions (final transcripts, template lookups) only
  // mutate the editor when their captured generation is still current.
  const sessionRef = useRef(0);
  // How many edits have landed in the editor (A1): a report response only
  // replaces the editor when neither the revision nor the session changed
  // while the request was pending.
  const editorRevisionRef = useRef(0);

  // Template manager: the folder's templates, the picked one, and the fill-in
  // macro dialog.
  const [templates, setTemplates] = useState<string[]>([]);
  const [templateName, setTemplateName] = useState<string>(AUTO_TEMPLATE);
  // True while a close operation is running (X/Escape/hotkey idempotency).
  const closingRef = useRef(false);
  // True while this box's dictation session is live: only then may recorder
  // previews and finals update its text. A hidden or idle box ignores them,
  // so an ordinary dictation with SmartCapture off can never leave its
  // transcript here for a later study (NEW-01).
  const captureSessionActiveRef = useRef(false);
  // Mirrors templateName for post-await staleness checks: the closure that
  // starts an async read sees the value from the render it was created in,
  // not the value the user has selected by the time the read resolves.
  const templateNameRef = useRef<string>(templateName);
  useEffect(() => {
    templateNameRef.current = templateName;
  }, [templateName]);

  const [fillBody, setFillBody] = useState<TemplateBody | null>(null);
  const fillBodyRef = useRef<TemplateBody | null>(null);
  const openFillBody = (body: TemplateBody | null) => {
    fillBodyRef.current = body;
    setFillBody(body);
  };
  const [fillValues, setFillValues] = useState<string[]>([]);
  const [status, setStatus] = useState<string | null>(null);
  const [generating, setGenerating] = useState(false);
  // The dictated findings a generated report was made from, kept so the
  // source is never lost in the editor.
  const [keptFindings, setKeptFindings] = useState<string | null>(null);
  const [reportWarnings, setReportWarnings] = useState<string[]>([]);

  const updateText = useCallback((value: string) => {
    if (value === textRef.current) return;
    textRef.current = value;
    editorRevisionRef.current += 1;
    setText(value);
  }, []);

  const rememberCaret = useCallback((element: HTMLTextAreaElement | null) => {
    if (element) caretRef.current = element.selectionStart ?? textRef.current.length;
  }, []);

  const loadTemplates = useCallback(async () => {
    const result = await commands.listReportTemplates();
    if (result.status === "ok") setTemplates(result.data);
    else setStatus(result.error);
  }, []);

  useEffect(() => {
    void loadTemplates();
  }, [loadTemplates]);

  /** Insert text at the cursor with the smart spacing of direct dictation. */
  const insertAtCaret = useCallback((insertion: string) => {
    const current = textRef.current;
    const caret = Math.min(caretRef.current, current.length);
    const before = current.slice(0, caret);
    const after = current.slice(caret);
    let segment = insertion;
    if (startsInWord(segment) && endsInWordish(before)) segment = " " + segment;
    if (endsInWordish(segment) && startsInWord(after)) segment = segment + " ";
    const next = before + segment + after;
    caretRef.current = (before + segment).length;
    sessionBeforeRef.current = before + segment;
    sessionAfterRef.current = after;
    dirtyRef.current = false;
    updateText(next);
  }, [updateText]);

  /** Replace the live-previewed dictation segment with the final transcript. */
  const replaceSessionSegment = useCallback((finalText: string) => {
    let segment = finalText;
    const before = sessionBeforeRef.current;
    const after = sessionAfterRef.current;
    if (startsInWord(segment) && endsInWordish(before)) segment = " " + segment;
    if (endsInWordish(segment) && startsInWord(after)) segment = segment + " ";
    const next = before + segment + after;
    caretRef.current = (before + segment).length;
    updateText(next);
  }, [updateText]);

  /** The old app's voice command: "use chest template" picks the template
   * instead of being transcribed. */
  const applyVoiceTemplateCommand = useCallback(
    async (finalText: string, session: number): Promise<boolean> => {
      const query = finalText.trim();
      const isTemplateCommand =
        query.length <= 120 &&
        /^(load|open|select|use|show)\b.+\btemplates?\b[.!?]?$/i.test(query);
      if (!isTemplateCommand) return false;
      const result = await commands.pickReportTemplate(query);
      // A new dictation started while the lookup ran: the stale completion
      // must not change the new session's template (A6).
      if (sessionRef.current !== session) return false;
      if (result.status === "error" || result.data === null || result.data === undefined) {
        return false;
      }
      setTemplateName(result.data);
      setStatus(t("smartCapture.templateByVoice", { name: result.data }));
      return true;
    },
    [t],
  );

  // Closing hides the window and inserts its (possibly edited) text at the
  // cursor of the window that regains focus.
  const closeAndInsert = async () => {
    // Close is idempotent: X, Escape and the global hotkey can all fire
    // while one close is already running, and each would schedule another
    // insertion of the same text. The first close wins; the guard lifts
    // once the operation settles so a failed close can be retried.
    if (closingRef.current) return;
    closingRef.current = true;
    // The box stops accepting dictation text the moment its close is
    // accepted: previews that arrive while the close runs belong to the
    // report target, not back into this box. Restored below if the close
    // fails and the session continues.
    const wasSessionActive = captureSessionActiveRef.current;
    captureSessionActiveRef.current = false;
    try {
      const closeSession = sessionRef.current;
      const closeRevision = editorRevisionRef.current;
      const textAtClose = textRef.current;
      const result = await commands.smartCaptureDismiss(textAtClose);
      if (result.status === "error") {
        // The close failed and the window stayed open: keep accepting text
        // if the recording is still running, and say why it failed.
        captureSessionActiveRef.current = wasSessionActive;
        setStatus(result.error);
        return;
      }
      if (result.data === "copiedToClipboard") {
        // The original target never regained focus, so nothing was typed
        // into the report. The text is on the clipboard; the box keeps it
        // until the user has pasted it, so it can never be lost silently.
        setStatus(t("smartCapture.copiedToClipboard"));
        return;
      }
      // Delivered into the target (or nothing to deliver). The box may
      // empty itself for the next study — and only if the editor still
      // shows this close's session and revision: a new dictation that
      // began while the close command was in flight owns the box now and
      // must not be wiped.
      if (
        clearAfterInsert() &&
        textAtClose.trim() !== "" &&
        sessionRef.current === closeSession &&
        editorRevisionRef.current === closeRevision
      ) {
        dirtyRef.current = true;
        updateText("");
        caretRef.current = 0;
        sessionBeforeRef.current = "";
        sessionAfterRef.current = "";
        setKeptFindings(null);
        setReportWarnings([]);
        setPendingFinal(null);
        setPendingReport(null);
      }
      setStatus(null);
    } catch (error) {
      captureSessionActiveRef.current = wasSessionActive;
      setStatus(String(error));
    } finally {
      closingRef.current = false;
    }
  };
  const closeRef = useRef(closeAndInsert);
  useEffect(() => {
    closeRef.current = closeAndInsert;
  });

  useEffect(() => {
    let disposed = false;
    let cleanup: (() => void)[] | null = null;
    const onGlobalKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        if (fillBodyRef.current !== null) openFillBody(null);
        else void closeRef.current();
      }
    };
    document.addEventListener("keydown", onGlobalKeyDown);
    void Promise.all([
      listen("smartcapture-start", () => {
        // Dictation through this box is live: previews and finals may
        // update its text (NEW-01 gate opens).
        captureSessionActiveRef.current = true;
        void loadTemplates();
        // A new dictation invalidates the restore snapshot and any report
        // warnings: they describe the previous report. A final from the
        // previous session that was never inserted is stale for the same
        // reason: its text belongs to the previous study.
        setKeptFindings(null);
        setReportWarnings([]);
        setPendingReport(null);
        setPendingFinal(null);
        // Dictation accumulates: the box keeps everything already captured.
        // New dictation lands where the cursor sits right now.
        dirtyRef.current = false;
        sessionRef.current += 1;
        const caret = Math.min(caretRef.current, textRef.current.length);
        sessionBeforeRef.current = textRef.current.slice(0, caret);
        sessionAfterRef.current = textRef.current.slice(caret);
        setPhase("recording");
      }),
      listen("smartcapture-close-request", () => { void closeRef.current(); }),
      listen<{ committed: string; tentative: string; display?: string | null }>("stream-text-event", (event) => {
        // An idle or hidden box ignores previews from sessions it is not
        // part of (NEW-01): ordinary dictation with SmartCapture off must
        // not seed this box for a later study.
        if (!captureSessionActiveRef.current) return;
        setPhase((current) => current === "ready" ? "recording" : current);
        if (!dirtyRef.current) {
          updateText(
            sessionBeforeRef.current +
              (event.payload.display ?? `${event.payload.committed}${event.payload.tentative}`) +
              sessionAfterRef.current,
          );
        }
      }),
      listen<string>("smartcapture-final", (event) => {
        if (!captureSessionActiveRef.current) return;
        setPhase("ready");
        const finalText = event.payload;
        // Capture the session now (A6): if a NEW dictation starts before the
        // async template lookup resolves, this final belongs to the older
        // session and must not splice into the new one.
        const session = sessionRef.current;
        applyVoiceTemplateCommand(finalText, session)
          .then((handled) => {
            if (sessionRef.current !== session) return;
            if (handled) return;
            if (dirtyRef.current) setPendingFinal(finalText);
            else replaceSessionSegment(finalText);
          })
          .catch(() => {
            if (sessionRef.current !== session) return;
            if (dirtyRef.current) setPendingFinal(finalText);
            else replaceSessionSegment(finalText);
          });
      }),
      listen<{ phase: string }>("stream-phase-event", (event) => {
        if (!captureSessionActiveRef.current) return;
        if (event.payload.phase === "working") setPhase("finalizing");
      }),
      listen("smartcapture-hidden", () => {
        // The settings toggle hides this window mid-recording: its dictation
        // session ends, and an invisible box must ignore previews.
        captureSessionActiveRef.current = false;
      }),
    ]).then((unlisten) => {
      if (disposed) unlisten.forEach((fn) => fn());
      else cleanup = unlisten;
    }).catch((error) => console.error("SmartCapture event listener setup failed:", error));
    return () => {
      disposed = true;
      document.removeEventListener("keydown", onGlobalKeyDown);
      cleanup?.forEach((fn) => fn());
    };
  }, [updateText, replaceSessionSegment, applyVoiceTemplateCommand, loadTemplates]);

  const insertPendingFinal = () => {
    if (pendingFinal === null) return;
    const finalText = pendingFinal;
    setPendingFinal(null);
    insertAtCaret(finalText);
  };

  /** A report generated while the editor changed: it is kept for explicit
   * review, never auto-inserted over newer text (A1). */
  const insertPendingReport = () => {
    if (pendingReport === null) return;
    const { report, findings, warnings } = pendingReport;
    setPendingReport(null);
    setKeptFindings(findings);
    setReportWarnings(warnings);
    updateText(report);
    caretRef.current = report.length;
    // Re-anchor the session refs: the full text was replaced, so the old
    // before/after anchors must not survive to splice stale text around.
    sessionBeforeRef.current = report;
    sessionAfterRef.current = "";
    dirtyRef.current = false;
  };

  const copyText = async () => {
    const result = await commands.smartCaptureCopyText(textRef.current);
    if (result.status === "error") console.error("Copy failed:", result.error);
    else setStatus(t("smartCapture.copied"));
  };

  const openFillDialog = async () => {
    if (
      templateName === AUTO_TEMPLATE ||
      templateName === NO_TEMPLATE ||
      fillBody !== null
    ) {
      return;
    }
    // The template read is async (a network-backed folder can be slow):
    // snapshot what the user had when they clicked, so a result that comes
    // back after they changed the selection, moved the caret or dictated is
    // discarded instead of inserted stale (#9).
    const requestSession = sessionRef.current;
    const requestRevision = editorRevisionRef.current;
    const requestTemplate = templateName;
    const result = await commands.readReportTemplate(templateName);
    if (
      sessionRef.current !== requestSession ||
      editorRevisionRef.current !== requestRevision ||
      templateNameRef.current !== requestTemplate
    ) {
      setStatus(t("smartCapture.templateChanged"));
      return;
    }
    if (result.status === "error") {
      setStatus(result.error);
      return;
    }
    if (result.data.fields.length === 0) {
      // No macro fields: the template body goes straight to the cursor, and
      // the selector moves off the template so a later Generate treats the
      // inserted text as findings instead of applying the template twice.
      insertAtCaret(result.data.text);
      setTemplateName(NO_TEMPLATE);
      setStatus(t("smartCapture.templateInserted"));
      return;
    }
    // Choice fields start empty: a clinical option is never silently
    // defaulted to its first option.
    setFillValues(
      result.data.fields.map((field) =>
        field.options === null ? "" : NO_CHOICE,
      ),
    );
    openFillBody(result.data);
  };

  const assembleTemplate = async () => {
    if (fillBody === null) return;
    // Every choice field needs an explicit answer before anything is typed.
    const missing = fillBody.fields
      .filter(
        (field, index) =>
          field.options !== null &&
          (!(fillValues[index] ?? "").trim() ||
            fillValues[index] === NO_CHOICE),
      )
      .map((field) => field.name);
    if (missing.length > 0) {
      setStatus(
        t("smartCapture.fillIncomplete", { fields: missing.join(", ") }),
      );
      return;
    }
    // Same staleness guard as the template read: the fill runs async, and
    // text or a new dictation that arrived while it ran must not be
    // spliced with the stale result.
    const requestSession = sessionRef.current;
    const requestRevision = editorRevisionRef.current;
    const result = await commands.fillReportTemplate(fillBody.name, fillValues);
    openFillBody(null);
    if (
      sessionRef.current !== requestSession ||
      editorRevisionRef.current !== requestRevision
    ) {
      setStatus(t("smartCapture.fillChanged"));
      return;
    }
    if (result.status === "error") {
      setStatus(result.error);
      return;
    }
    insertAtCaret(result.data);
    // The filled template is now the working text; a later Generate must not
    // re-send the same template structure a second time.
    setTemplateName(NO_TEMPLATE);
    setStatus(t("smartCapture.templateFilled"));
  };

  const generateReport = async () => {
    if (generating) return;
    const findings = textRef.current.trim();
    if (!findings) {
      setStatus(t("smartCapture.nothingToGenerate"));
      return;
    }
    setGenerating(true);
    setStatus(t("smartCapture.generating"));
    // Snapshot the editor revision and session generation (A1): dictation
    // or edits that land while the request is pending must not be silently
    // overwritten by the returning report.
    const revisionAtRequest = editorRevisionRef.current;
    const sessionAtRequest = sessionRef.current;
    try {
      const result = await commands.generateReportFromTemplate(
        findings,
        templateName === AUTO_TEMPLATE || templateName === NO_TEMPLATE
          ? ""
          : templateName,
      );
      if (result.status === "error") {
        if (sessionRef.current === sessionAtRequest) {
          setStatus(t("smartCapture.generateFailed", { error: result.error }));
        }
        return;
      }
      if (
        editorRevisionRef.current !== revisionAtRequest ||
        sessionRef.current !== sessionAtRequest
      ) {
        // The editor moved on: hold the report for an explicit review
        // instead of replacing newer dictation.
        setPendingReport({
          report: result.data.report,
          findings,
          warnings: result.data.warnings,
        });
        setStatus(t("smartCapture.reportStale"));
        return;
      }
      // The dictated findings are kept restorable; nothing is accepted
      // silently.
      setKeptFindings(findings);
      setReportWarnings(result.data.warnings);
      updateText(result.data.report);
      caretRef.current = result.data.report.length;
      sessionBeforeRef.current = result.data.report;
      sessionAfterRef.current = "";
      dirtyRef.current = false;
      const fromTemplate = result.data.template_used
        ? ` ${t("smartCapture.generatedFrom", { name: result.data.template_used })}`
        : "";
      const warningLine = result.data.warnings.length
        ? ` ${t("smartCapture.reportWarnings", { count: result.data.warnings.length })}`
        : "";
      setStatus(
        `${t("smartCapture.reportReady")}${fromTemplate}${warningLine}`,
      );
    } catch (error) {
      if (sessionRef.current === sessionAtRequest) {
        setStatus(t("smartCapture.generateFailed", { error: String(error) }));
      }
    } finally {
      setGenerating(false);
    }
  };

  const restoreFindings = () => {
    if (keptFindings === null) return;
    setKeptFindings(null);
    updateText(keptFindings);
    caretRef.current = keptFindings.length;
    sessionBeforeRef.current = keptFindings;
    sessionAfterRef.current = "";
    dirtyRef.current = false;
  };

  /** Explicitly drop the kept-findings snapshot (A10): edits no longer
   * destroy the restore source on their own. */
  const discardFindings = () => {
    setKeptFindings(null);
    setStatus(t("smartCapture.findingsDiscarded"));
  };

  return <main className="h-full w-full p-1 text-slate-800">
    <section className="relative flex h-full flex-col overflow-hidden rounded-[10px] border border-slate-300/80 shadow-lg backdrop-blur-xl" style={{ backgroundColor: `rgba(255,255,255,${opacity / 100})` }}>
      <header data-tauri-drag-region className="flex h-6 shrink-0 items-center justify-between border-b border-slate-200 px-2">
        <div data-tauri-drag-region className="flex items-center gap-1.5 text-[11px] font-semibold leading-none text-slate-700"><span className={`h-1.5 w-1.5 rounded-full ${phase === "ready" ? "bg-slate-400" : "bg-rose-500 animate-pulse"}`} />{t("smartCapture.windowTitle")}</div>
        <div className="flex items-center gap-1.5">
          <label className="flex items-center gap-1 text-[9px] text-slate-500" title={t("smartCapture.opacity")}><span>{t("smartCapture.opacityShort")}</span><input aria-label={t("smartCapture.opacity")} type="range" min="55" max="100" value={opacity} onChange={(event) => setOpacity(Number(event.target.value))} className="h-3 w-14 accent-cyan-600" /></label>
          <button type="button" aria-label={t("smartCapture.close")} title={t("smartCapture.close")} onClick={() => void closeAndInsert()} className="rounded p-0.5 text-slate-500 hover:bg-slate-100 hover:text-slate-900"><X size={13} /></button>
        </div>
      </header>
      <textarea
        aria-label={t("smartCapture.editorLabel")}
        value={text}
        onChange={(event) => {
          // An edit no longer discards the kept findings on its own (A10):
          // the restore source survives until restore, discard, or a new
          // dictation/report.
          dirtyRef.current = true;
          updateText(event.target.value);
          rememberCaret(event.target);
          setReportWarnings([]);
        }}
        onSelect={(event) => rememberCaret(event.currentTarget)}
        onKeyUp={(event) => rememberCaret(event.currentTarget)}
        placeholder={t("smartCapture.placeholder")}
        className="min-h-0 flex-1 resize-none border-0 bg-transparent p-3 text-sm leading-6 text-slate-800 outline-none placeholder:text-slate-400"
        spellCheck
      />
      {pendingFinal !== null && <div className="flex shrink-0 items-center justify-between gap-2 border-t border-amber-300 bg-amber-50 px-3 py-2"><span className="text-xs text-amber-800">{t("smartCapture.finalReady")}</span><button type="button" onClick={insertPendingFinal} className="inline-flex items-center gap-1 rounded-md bg-amber-100 px-2 py-1 text-xs text-amber-900 hover:bg-amber-200"><RefreshCw size={12} />{t("smartCapture.useFinal")}</button></div>}
      {pendingReport !== null && (
        <div className="flex shrink-0 items-center justify-between gap-2 border-t border-amber-300 bg-amber-50 px-3 py-2">
          <span className="text-xs text-amber-800">{t("smartCapture.reportStaleReady")}</span>
          <button type="button" onClick={insertPendingReport} className="inline-flex items-center gap-1 rounded-md bg-amber-100 px-2 py-1 text-xs text-amber-900 hover:bg-amber-200"><Sparkles size={12} />{t("smartCapture.useReport")}</button>
        </div>
      )}
      {keptFindings !== null && (
        <div className="flex shrink-0 items-center justify-between gap-2 border-t border-slate-200 bg-cyan-50 px-3 py-1.5">
          <span className="text-[11px] text-cyan-800">{t("smartCapture.findingsKept")}</span>
          <div className="flex items-center gap-1">
            <button type="button" onClick={restoreFindings} className="rounded-md bg-cyan-100 px-2 py-0.5 text-[11px] font-medium text-cyan-900 hover:bg-cyan-200">{t("smartCapture.restoreFindings")}</button>
            <button type="button" onClick={discardFindings} aria-label={t("smartCapture.discardFindings")} title={t("smartCapture.discardFindings")} className="rounded-md p-0.5 text-cyan-700 hover:bg-cyan-100"><X size={11} /></button>
          </div>
        </div>
      )}
      {reportWarnings.length > 0 && (
        <ul className="shrink-0 space-y-0.5 border-t border-amber-300 bg-amber-50 px-3 py-1.5">
          {reportWarnings.map((warning) => (
            <li key={warning} className="text-[11px] leading-4 text-amber-800">&#9888; {warning}</li>
          ))}
        </ul>
      )}
      {status !== null && <div className="flex shrink-0 items-center justify-between gap-2 border-t border-slate-200 bg-slate-50 px-3 py-1.5"><span className="truncate text-[11px] text-slate-600">{status}</span><button type="button" onClick={() => { setStatus(null); setReportWarnings([]); }} className="rounded p-0.5 text-slate-400 hover:text-slate-700" aria-label={t("smartCapture.dismissStatus")}><X size={11} /></button></div>}
      <div className="flex shrink-0 items-center gap-1.5 border-t border-slate-200 px-2.5 py-1.5">
        <span className="text-[10px] font-semibold uppercase tracking-wide text-slate-500">{t("smartCapture.template")}</span>
        <select
          aria-label={t("smartCapture.template")}
          value={templateName}
          onChange={(event) => { setTemplateName(event.target.value); setStatus(null); setReportWarnings([]); }}
          className="min-w-0 flex-1 rounded-md border border-slate-200 bg-white px-1.5 py-1 text-[11px] text-slate-700 outline-none focus:border-cyan-500"
        >
          <option value={AUTO_TEMPLATE}>{t("smartCapture.templateAuto")}</option>
          <option value={NO_TEMPLATE}>{t("smartCapture.templateNone")}</option>
          {templates.map((name) => <option key={name} value={name}>{name}</option>)}
        </select>
        {templates.includes(templateName) && <button type="button" onClick={() => void openFillDialog()} title={t("smartCapture.fillTemplate")} className="inline-flex shrink-0 items-center gap-1 rounded-md border border-slate-200 bg-white px-1.5 py-1 text-[11px] font-medium text-slate-700 hover:bg-slate-50"><ListPlus size={12} />{t("smartCapture.fill")}</button>}
        <button type="button" onClick={() => void commands.openReportTemplatesFolder()} title={t("smartCapture.openTemplates")} aria-label={t("smartCapture.openTemplates")} className="shrink-0 rounded-md p-1 text-slate-500 hover:bg-slate-100 hover:text-slate-900"><FolderOpen size={13} /></button>
      </div>
      <footer className="flex shrink-0 items-center justify-between gap-2 border-t border-slate-200 px-2.5 py-1">
        <span className="text-[11px] text-slate-500">{text.length.toLocaleString()} {t("smartCapture.characters")}</span>
        <div className="flex items-center gap-1">
          <button type="button" onClick={() => void generateReport()} disabled={generating} className="inline-flex items-center gap-1 rounded-md bg-cyan-600 px-2.5 py-1 text-[11px] font-semibold text-white hover:bg-cyan-700 disabled:opacity-60"><Sparkles size={12} />{generating ? t("smartCapture.generating") : t("smartCapture.generate")}</button>
          <button type="button" onClick={() => void copyText()} className="rounded-md p-1 text-slate-500 hover:bg-slate-100 hover:text-slate-900" aria-label={t("common.copy")} title={t("common.copy")}><Copy size={14} /></button>
          <button type="button" onClick={() => { dirtyRef.current = true; updateText(""); caretRef.current = 0; sessionBeforeRef.current = ""; sessionAfterRef.current = ""; setKeptFindings(null); setReportWarnings([]); }} className="rounded-md p-1 text-slate-500 hover:bg-slate-100 hover:text-slate-900" aria-label={t("smartCapture.clear")}><Trash2 size={14} /></button>
        </div>
      </footer>

      {fillBody !== null && (
        <div className="absolute inset-0 flex items-center justify-center bg-slate-900/20 p-3" role="dialog" aria-label={t("smartCapture.fillTitle")}>
          <div className="flex max-h-full w-full flex-col overflow-hidden rounded-lg border border-slate-300 bg-white shadow-xl">
            <div className="shrink-0 border-b border-slate-200 bg-slate-50 px-3 py-2 text-xs font-semibold text-slate-700">{t("smartCapture.fillTitle")} — {fillBody.name}</div>
            <div className="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto px-3 py-2.5">
              {fillBody.fields.map((field, index) => (
                <label key={`${field.name}-${index}`} className="flex flex-col gap-0.5">
                  <span className="text-[10px] font-semibold uppercase tracking-wide text-slate-500">{field.name}</span>
                  {field.options === null ? (
                    <input
                      autoFocus={index === 0}
                      value={fillValues[index] ?? ""}
                      onChange={(event) => setFillValues((current) => current.map((value, position) => position === index ? event.target.value : value))}
                      onKeyDown={(event) => {
                        if (event.key === "Enter") {
                          event.preventDefault();
                          const inputs = Array.from(
                            document.querySelectorAll<HTMLElement>(
                              "input[data-fill-index], select[data-fill-index]",
                            ),
                          ) as (HTMLInputElement & { focus: () => void })[];
                          const next = inputs.find((input) => Number(input.dataset.fillIndex) > index);
                          if (next) next.focus();
                          else void assembleTemplate();
                        }
                      }}
                      data-fill-index={index}
                      className="rounded-md border border-slate-200 px-2 py-1 text-xs text-slate-800 outline-none focus:border-cyan-500"
                    />
                  ) : (
                    <select
                      autoFocus={index === 0}
                      value={fillValues[index] ?? NO_CHOICE}
                      onChange={(event) => setFillValues((current) => current.map((value, position) => position === index ? event.target.value : value))}
                      data-fill-index={index}
                      className="rounded-md border border-slate-200 bg-white px-2 py-1 text-xs text-slate-800 outline-none focus:border-cyan-500"
                    >
                      <option disabled value={NO_CHOICE}>{t("smartCapture.choose")}</option>
                      {field.options.map((option) => <option key={option} value={option}>{option}</option>)}
                    </select>
                  )}
                </label>
              ))}
            </div>
            <div className="flex shrink-0 items-center justify-end gap-2 border-t border-slate-200 bg-slate-50 px-3 py-2">
              <button type="button" onClick={() => openFillBody(null)} className="rounded-md border border-slate-200 bg-white px-2.5 py-1 text-xs text-slate-600 hover:bg-slate-100">{t("smartCapture.cancel")}</button>
              <button type="button" onClick={() => void assembleTemplate()} className="rounded-md bg-cyan-600 px-2.5 py-1 text-xs font-semibold text-white hover:bg-cyan-700">{t("smartCapture.insertAssembled")}</button>
            </div>
          </div>
        </div>
      )}
    </section>
  </main>;
};

export default SmartCapture;
