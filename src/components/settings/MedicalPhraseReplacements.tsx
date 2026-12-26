import React, { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import type { MedicalPhraseReplacement } from "@/bindings";
import { useSettings } from "../../hooks/useSettings";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";
import { SettingContainer } from "../ui/SettingContainer";
import { notify } from "@/stores/noticeStore";

interface Props { descriptionMode?: "inline" | "tooltip"; grouped?: boolean; }
const normalizeFind = (value: string) => value.trim().replace(/\s+/g, " ").toLocaleLowerCase("en-US");
const encodeCell = (value: string) => value.replace(/\\/g, "\\\\").replace(/\t/g, "\\t").replace(/\r?\n/g, "\\n");
const decodeCell = (value: string) => value.replace(/\\([\\tn])/g, (_, code: string) => code === "n" ? "\n" : code === "t" ? "\t" : "\\");

export const MedicalPhraseReplacements: React.FC<Props> = ({ descriptionMode = "inline", grouped = false }) => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating, isLoading } = useSettings();
  const savedRules = getSetting("medical_phrase_replacements") ?? [];
  const savedJson = JSON.stringify(savedRules);
  const [rules, setRules] = useState<MedicalPhraseReplacement[]>(savedRules);
  const [find, setFind] = useState("");
  const [replacement, setReplacement] = useState("");
  const [expanded, setExpanded] = useState(false);
  useEffect(() => setRules(JSON.parse(savedJson) as MedicalPhraseReplacement[]), [savedJson]);
  const busy = isUpdating("medical_phrase_replacements") || isLoading;
  const normalizedFinds = rules.map((rule) => normalizeFind(rule.find));
  const duplicate = new Set(normalizedFinds).size !== normalizedFinds.length;
  const invalid = rules.some((rule) => !rule.find.trim() || rule.find.length > 200 || rule.replacement.length > 2000);
  const dirty = JSON.stringify(rules) !== savedJson;

  const edit = (index: number, field: keyof MedicalPhraseReplacement, value: string) => {
    setRules((current) => current.map((item, i) => i === index ? { ...item, [field]: value } : item));
  };
  const add = () => {
    const cleaned = find.trim();
    if (!cleaned || cleaned.length > 200 || replacement.length > 2000 || normalizedFinds.includes(normalizeFind(cleaned)) || rules.length >= 2000) return;
    setRules((current) => [...current, { find: cleaned, replacement }]);
    setFind(""); setReplacement(""); setExpanded(true);
  };
  const save = async () => {
    await updateSetting("medical_phrase_replacements", rules);
  };
  const exportTsv = () => {
    const content = ["find\treplacement", ...rules.map((rule) => `${encodeCell(rule.find)}\t${encodeCell(rule.replacement)}`)].join("\n");
    const url = URL.createObjectURL(new Blob([content], { type: "text/tab-separated-values;charset=utf-8" }));
    const anchor = document.createElement("a"); anchor.href = url; anchor.download = "medical-phrase-replacements.tsv"; anchor.click(); window.setTimeout(() => URL.revokeObjectURL(url), 1000);
  };
  const importTsv = async (event: React.ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (!file) return;
    try {
      const lines = (await file.text()).replace(/^\uFEFF/, "").split(/\r?\n/).filter(Boolean);
      const parsed = lines.filter((line, index) => !(index === 0 && /^find\s+replacement$/i.test(line))).map((line) => {
        const tab = line.indexOf("\t");
        if (tab < 0) throw new Error(t("settings.advanced.medicalPhraseReplacements.invalidTsv"));
        return { find: decodeCell(line.slice(0, tab)), replacement: decodeCell(line.slice(tab + 1)) };
      });
      if (parsed.length > 2000 || parsed.some((rule) => !rule.find.trim() || rule.find.length > 200 || rule.replacement.length > 2000)) throw new Error(t("settings.advanced.medicalPhraseReplacements.invalidTsv"));
      const names = parsed.map((rule) => normalizeFind(rule.find));
      if (new Set(names).size !== names.length) throw new Error(t("settings.advanced.medicalPhraseReplacements.duplicate"));
      setRules(parsed);
      setExpanded(true);
      notify({ title: t("settings.advanced.medicalPhraseReplacements.imported", { count: parsed.length }), level: "success" });
    } catch (error) { notify({ title: t("settings.advanced.medicalPhraseReplacements.importError"), detail: error instanceof Error ? error.message : String(error) }); }
  };

  return <SettingContainer title={t("settings.advanced.medicalPhraseReplacements.title")} description={t("settings.advanced.medicalPhraseReplacements.description")} descriptionMode={descriptionMode} grouped={grouped} layout="stacked">
    <div className="flex flex-wrap justify-between gap-2">
      <Button type="button" variant="secondary" size="sm" aria-expanded={expanded} onClick={() => setExpanded((value) => !value)}>{expanded ? t("settings.advanced.medicalPhraseReplacements.hide") : t("settings.advanced.medicalPhraseReplacements.show", { count: rules.length })}</Button>
      <div className="flex flex-wrap gap-2">
        <label className="inline-flex items-center rounded-md border border-mid-gray/50 px-3 py-1 text-sm cursor-pointer hover:bg-logo-primary/10">{t("settings.advanced.medicalPhraseReplacements.import")}<input aria-label={t("settings.advanced.medicalPhraseReplacements.import")} type="file" accept=".tsv,text/tab-separated-values,text/plain" className="hidden" disabled={busy} onChange={importTsv} /></label>
        <Button type="button" variant="secondary" size="sm" disabled={busy || rules.length === 0} onClick={exportTsv}>{t("settings.advanced.medicalPhraseReplacements.export")}</Button>
      </div>
    </div>
    {expanded && <div className="space-y-3 mt-3">
      <p className="text-xs text-mid-gray">{t("settings.advanced.medicalPhraseReplacements.help")}</p>
      {dirty && <p role="status" className="text-xs text-amber-600">{t("settings.advanced.medicalPhraseReplacements.unsavedChanges")}</p>}
      <div className="grid grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto] gap-2 text-xs font-medium text-mid-gray"><span>{t("settings.advanced.medicalPhraseReplacements.find")}</span><span>{t("settings.advanced.medicalPhraseReplacements.replacement")}</span><span /></div>
      {rules.map((rule, index) => <div key={index} className="grid grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto] items-center gap-2">
        <Input aria-label={`${t("settings.advanced.medicalPhraseReplacements.find")} ${index + 1}`} value={rule.find} maxLength={200} className="min-w-0 w-full" disabled={busy} onChange={(event) => edit(index, "find", event.target.value)} />
        <textarea aria-label={`${t("settings.advanced.medicalPhraseReplacements.replacement")} ${index + 1}`} value={rule.replacement} maxLength={2000} rows={Math.min(4, Math.max(1, rule.replacement.split("\n").length))} className="min-w-0 w-full rounded-md border border-mid-gray/80 bg-mid-gray/10 px-2 py-1 text-sm" disabled={busy} onChange={(event) => edit(index, "replacement", event.target.value)} />
        <Button type="button" variant="danger-ghost" size="sm" disabled={busy} onClick={() => setRules((current) => current.filter((_, i) => i !== index))}>{t("settings.advanced.medicalPhraseReplacements.delete")}</Button>
      </div>)}
      <div className="grid grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto] gap-2 border-t border-mid-gray/20 pt-3">
        <Input value={find} maxLength={200} placeholder={t("settings.advanced.medicalPhraseReplacements.findPlaceholder")} aria-label={t("settings.advanced.medicalPhraseReplacements.findPlaceholder")} disabled={busy} className="min-w-0 w-full" onChange={(event) => setFind(event.target.value)} />
        <textarea value={replacement} maxLength={2000} rows={1} placeholder={t("settings.advanced.medicalPhraseReplacements.replacementPlaceholder")} aria-label={t("settings.advanced.medicalPhraseReplacements.replacementPlaceholder")} disabled={busy} className="min-w-0 w-full rounded-md border border-mid-gray/80 bg-mid-gray/10 px-2 py-1 text-sm" onChange={(event) => setReplacement(event.target.value)} />
        <Button type="button" size="sm" disabled={busy || !find.trim() || find.length > 200 || replacement.length > 2000 || normalizedFinds.includes(normalizeFind(find)) || rules.length >= 2000} onClick={add}>{t("settings.advanced.medicalPhraseReplacements.add")}</Button>
      </div>
      {!busy && (!find.trim() || find.length > 200 || replacement.length > 2000 || normalizedFinds.includes(normalizeFind(find)) || rules.length >= 2000) && <p className="text-xs text-mid-gray">{t("settings.advanced.medicalPhraseReplacements.addDisabledReason")}</p>}
      {duplicate && <p className="text-xs text-red-500">{t("settings.advanced.medicalPhraseReplacements.duplicate")}</p>}
      {invalid && <p className="text-xs text-red-500">{t("settings.advanced.medicalPhraseReplacements.validation")}</p>}
      <div className="flex flex-wrap gap-2"><Button type="button" disabled={busy || !dirty || invalid || duplicate} onClick={save}>{t("settings.advanced.medicalPhraseReplacements.save")}</Button></div>
    </div>}
  </SettingContainer>;
};
