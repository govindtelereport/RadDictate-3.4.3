import React, { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import type { MedicalCommandProfile, MedicalCommandRule } from "@/bindings";
import { useSettings } from "../../hooks/useSettings";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";
import { SettingContainer } from "../ui/SettingContainer";
import { ToggleSwitch } from "../ui/ToggleSwitch";
import { notify } from "@/stores/noticeStore";

interface Props { descriptionMode?: "inline" | "tooltip"; grouped?: boolean; }
const normalize = (value: string) => value.trim().replace(/\s+/g, " ").toLocaleLowerCase("en-US");

export const MedicalCommandProfiles: React.FC<Props> = ({ descriptionMode = "inline", grouped = false }) => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, resetSetting, isUpdating, isLoading } = useSettings();
  const savedProfiles = getSetting("medical_command_profiles") ?? [];
  const savedJson = JSON.stringify(savedProfiles);
  const [profiles, setProfiles] = useState<MedicalCommandProfile[]>(savedProfiles);
  const [selectedId, setSelectedId] = useState(getSetting("active_medical_command_profile_id") ?? "medasr");
  const [newPhrase, setNewPhrase] = useState("");
  const [newReplacement, setNewReplacement] = useState("");
  const [expanded, setExpanded] = useState(true);
  const [saving, setSaving] = useState(false);

  const enabled = getSetting("medical_command_profiles_enabled") ?? true;
  const autoSelect = getSetting("medical_command_profile_auto") ?? true;
  const activeId = getSetting("active_medical_command_profile_id") ?? "medasr";
  const activeProfile = profiles.find((profile) => profile.id === selectedId) ?? profiles[0];
  const dirty = JSON.stringify(profiles) !== savedJson || (!autoSelect && selectedId !== activeId);
  const busy = isLoading || saving || isUpdating("medical_command_profiles");

  useEffect(() => {
    setProfiles(JSON.parse(savedJson) as MedicalCommandProfile[]);
  }, [savedJson]);
  useEffect(() => setSelectedId(activeId), [activeId]);

  const updateProfile = (id: string, update: (profile: MedicalCommandProfile) => MedicalCommandProfile) => {
    setProfiles((current) => current.map((profile) => profile.id === id ? update(profile) : profile));
  };
  const updateRule = (index: number, field: keyof MedicalCommandRule, value: string) => {
    if (!activeProfile) return;
    updateProfile(activeProfile.id, (profile) => ({
      ...profile,
      rules: profile.rules.map((rule, i) => i === index ? { ...rule, [field]: value } : rule),
    }));
  };
  const addRule = () => {
    if (!activeProfile || !newPhrase.trim()) return;
    if (activeProfile.rules.length >= 500 || newPhrase.length > 200 || newReplacement.length > 2000) return;
    const duplicate = activeProfile.rules.some((rule) => normalize(rule.phrase) === normalize(newPhrase));
    if (duplicate) {
      notify({ title: t("settings.advanced.medicalCommandProfiles.duplicate") });
      return;
    }
    updateProfile(activeProfile.id, (profile) => ({
      ...profile,
      rules: [...profile.rules, { phrase: newPhrase.trim(), replacement: newReplacement }],
    }));
    setNewPhrase("");
    setNewReplacement("");
    setExpanded(true);
  };
  const createProfile = () => {
    if (profiles.length >= 32) return;
    const id = `custom_${Date.now()}`;
    setProfiles((current) => [...current, { id, name: t("settings.advanced.medicalCommandProfiles.newProfile"), rules: [] }]);
    setSelectedId(id);
    setExpanded(true);
  };
  const deleteProfile = () => {
    if (!activeProfile || profiles.length <= 1 || !activeProfile.id.startsWith("custom_")) return;
    const next = profiles.filter((profile) => profile.id !== activeProfile.id);
    setProfiles(next);
    setSelectedId(next[0].id);
  };
  const save = async () => {
    const hasDuplicatePhrases = profiles.some((profile) => {
      const phrases = profile.rules.map((rule) => normalize(rule.phrase));
      return new Set(phrases).size !== phrases.length;
    });
    const invalid = profiles.some((profile) => profile.name.trim().length === 0 || profile.name.length > 60 || profile.rules.length > 500 || profile.rules.some((rule) => !rule.phrase.trim() || rule.phrase.length > 200 || rule.replacement.length > 2000));
    if (invalid || hasDuplicatePhrases) {
      notify({ title: t("settings.advanced.medicalCommandProfiles.validation") });
      return;
    }
    setSaving(true);
    try {
      await updateSetting("medical_command_profiles", profiles);
      if (!autoSelect && selectedId !== activeId) await updateSetting("active_medical_command_profile_id", selectedId);
      notify({ title: t("settings.advanced.medicalCommandProfiles.saved"), level: "success" });
    } catch (error) {
      notify({ title: t("settings.advanced.medicalCommandProfiles.saveError"), detail: error instanceof Error ? error.message : String(error) });
    } finally {
      setSaving(false);
    }
  };

  const normalizedPhrases = activeProfile?.rules.map((rule) => normalize(rule.phrase)) ?? [];
  const duplicateRules = new Set(normalizedPhrases).size !== normalizedPhrases.length;
  const invalidRules = profiles.some((profile) => {
    const phrases = profile.rules.map((rule) => normalize(rule.phrase));
    return !profile.name.trim() || profile.name.length > 60 || profile.rules.length > 500
      || new Set(phrases).size !== phrases.length
      || profile.rules.some((rule) => !rule.phrase.trim() || rule.phrase.length > 200 || rule.replacement.length > 2000);
  });

  return <SettingContainer title={t("settings.advanced.medicalCommandProfiles.title")} description={t("settings.advanced.medicalCommandProfiles.description")} descriptionMode={descriptionMode} grouped={grouped} layout="stacked">
    <ToggleSwitch checked={enabled} onChange={(value) => updateSetting("medical_command_profiles_enabled", value)} isUpdating={isUpdating("medical_command_profiles_enabled")} label={t("settings.advanced.medicalCommandProfiles.enabledTitle")} description={t("settings.advanced.medicalCommandProfiles.enabledDescription")} descriptionMode={descriptionMode} grouped={grouped} />
    <ToggleSwitch checked={autoSelect} onChange={(value) => updateSetting("medical_command_profile_auto", value)} isUpdating={isUpdating("medical_command_profile_auto")} label={t("settings.advanced.medicalCommandProfiles.autoSelectTitle")} description={t("settings.advanced.medicalCommandProfiles.autoSelectDescription")} descriptionMode={descriptionMode} grouped={grouped} />

    <div className="flex flex-wrap items-center gap-2">
      <label htmlFor="medical-command-profile" className="text-sm">{t("settings.advanced.medicalCommandProfiles.profileToEdit")}</label>
      <select id="medical-command-profile" className="min-w-40 rounded-md border border-mid-gray/50 bg-background-ui px-2 py-1 text-sm" value={activeProfile?.id ?? ""} disabled={!enabled || busy} onChange={(event) => setSelectedId(event.target.value)}>
        {profiles.map((profile) => <option key={profile.id} value={profile.id}>{profile.name}</option>)}
      </select>
      <Button type="button" variant="secondary" size="sm" disabled={busy || profiles.length >= 32} onClick={createProfile}>{t("settings.advanced.medicalCommandProfiles.createProfile")}</Button>
      <Button type="button" variant="danger-ghost" size="sm" disabled={busy || profiles.length <= 1 || !activeProfile?.id.startsWith("custom_")} onClick={deleteProfile}>{t("settings.advanced.medicalCommandProfiles.deleteProfile")}</Button>
      <Button type="button" variant="ghost" size="sm" disabled={busy} onClick={() => setExpanded((current) => !current)}>{expanded ? t("settings.advanced.medicalCommandProfiles.hideRules") : t("settings.advanced.medicalCommandProfiles.showRules", { count: activeProfile?.rules.length ?? 0 })}</Button>
    </div>
    {autoSelect && <p className="text-xs text-mid-gray">{t("settings.advanced.medicalCommandProfiles.autoSelectEditHint")}</p>}

    {activeProfile && expanded && <div className="space-y-3">
      <label className="block max-w-sm space-y-1 text-xs text-mid-gray">{t("settings.advanced.medicalCommandProfiles.profileName")}
        <Input value={activeProfile.name} maxLength={60} disabled={busy} onChange={(event) => updateProfile(activeProfile.id, (profile) => ({ ...profile, name: event.target.value }))} />
      </label>
      <p className="text-xs text-mid-gray">{t("settings.advanced.medicalCommandProfiles.help")}</p>
      <div className="grid grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto] gap-2 text-xs font-medium text-mid-gray"><span>{t("settings.advanced.medicalCommandProfiles.phrase")}</span><span>{t("settings.advanced.medicalCommandProfiles.replacement")}</span><span /></div>
      {activeProfile.rules.map((rule, index) => <div key={`${activeProfile.id}-${index}`} className="grid grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto] items-center gap-2">
        <Input className="min-w-0 w-full" maxLength={200} aria-label={`${t("settings.advanced.medicalCommandProfiles.phrase")} ${index + 1}`} value={rule.phrase} disabled={busy} onChange={(event) => updateRule(index, "phrase", event.target.value)} />
        <textarea className="min-w-0 w-full rounded-md border border-mid-gray/80 bg-mid-gray/10 px-2 py-1 text-sm" rows={Math.min(3, Math.max(1, rule.replacement.split("\n").length))} maxLength={2000} aria-label={`${t("settings.advanced.medicalCommandProfiles.replacement")} ${index + 1}`} value={rule.replacement} disabled={busy} onChange={(event) => updateRule(index, "replacement", event.target.value)} />
        <Button type="button" variant="danger-ghost" size="sm" disabled={busy} onClick={() => updateProfile(activeProfile.id, (profile) => ({ ...profile, rules: profile.rules.filter((_, i) => i !== index) }))}>{t("settings.advanced.medicalCommandProfiles.delete")}</Button>
      </div>)}
      <div className="grid grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto] gap-2 border-t border-mid-gray/20 pt-3">
        <Input className="min-w-0 w-full" maxLength={200} value={newPhrase} disabled={busy} placeholder={t("settings.advanced.medicalCommandProfiles.phrasePlaceholder")} aria-label={t("settings.advanced.medicalCommandProfiles.phrasePlaceholder")} onChange={(event) => setNewPhrase(event.target.value)} />
        <textarea className="min-w-0 w-full rounded-md border border-mid-gray/80 bg-mid-gray/10 px-2 py-1 text-sm" rows={1} maxLength={2000} value={newReplacement} disabled={busy} placeholder={t("settings.advanced.medicalCommandProfiles.replacementPlaceholder")} aria-label={t("settings.advanced.medicalCommandProfiles.replacementPlaceholder")} onChange={(event) => setNewReplacement(event.target.value)} />
        <Button type="button" size="sm" disabled={busy || !newPhrase.trim() || newPhrase.length > 200 || newReplacement.length > 2000 || normalizedPhrases.includes(normalize(newPhrase)) || activeProfile.rules.length >= 500} onClick={addRule}>{t("settings.advanced.medicalCommandProfiles.add")}</Button>
      </div>
      {(duplicateRules || invalidRules) && <p role="alert" className="text-xs text-red-500">{t("settings.advanced.medicalCommandProfiles.validation")}</p>}
    </div>}

    {dirty && <p role="status" className="text-xs text-amber-600">{t("settings.advanced.medicalCommandProfiles.unsavedChanges")}</p>}
    <div className="flex justify-end gap-2"><Button type="button" variant="secondary" disabled={busy} onClick={() => void resetSetting("medical_command_profiles")}>{t("settings.advanced.medicalMarkerRules.reset")}</Button><Button type="button" disabled={busy || !dirty || duplicateRules || invalidRules} onClick={() => void save()}>{t("settings.advanced.medicalCommandProfiles.save")}</Button></div>
  </SettingContainer>;
};
