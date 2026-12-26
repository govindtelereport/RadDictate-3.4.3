import React, { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { commands, type OmiDictationMode, type SpeechToTextProvider } from "@/bindings";
import { useSettings } from "../../hooks/useSettings";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";
import { SettingContainer } from "../ui/SettingContainer";
import { ToggleSwitch } from "../ui/ToggleSwitch";
import { notify } from "@/stores/noticeStore";

const customProvider = (id: string, label: string): SpeechToTextProvider => ({
  id, label, endpoint: "", model: "", auth_header: "Authorization", auth_prefix: "Bearer ",
  file_field: "file", model_field: "model", language_field: "language", language: "en",
  response_format_field: "response_format", response_format: "json", response_text_field: "text", vocabulary_field: "",
});

export const SpeechToTextApiSettings: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating } = useSettings();
  const savedProviders = getSetting("speech_to_text_providers") ?? [];
  const savedJson = JSON.stringify(savedProviders);
  const activeProviderId = getSetting("active_stt_provider_id") ?? "groq";
  const [providers, setProviders] = useState<SpeechToTextProvider[]>(savedProviders);
  const [selectedId, setSelectedId] = useState(activeProviderId);
  const [apiKey, setApiKey] = useState("");
  const [saving, setSaving] = useState(false);
  const [showAdvanced, setShowAdvanced] = useState(false);
  const enabled = getSetting("stt_api_enabled") ?? false;
  const keyMap = getSetting("stt_api_keys") ?? {};
  const selected = providers.find((provider) => provider.id === selectedId) ?? providers[0];
  const savedKeyExists = Boolean(selected && keyMap[selected.id]);
  const dirty = JSON.stringify(providers) !== savedJson || selectedId !== activeProviderId || apiKey.trim().length > 0;
  const omiMode = getSetting("omi_dictation_mode") ?? "literal";
  // Omi's dictation modes transcribe English only; conversation mode has no such limit.
  const omiLanguageUnsupported = selected?.id === "omi" && omiMode !== "conversation" && !["", "auto", "en"].includes(selected.language.trim().toLowerCase());

  useEffect(() => setProviders(JSON.parse(savedJson) as SpeechToTextProvider[]), [savedJson]);
  useEffect(() => setSelectedId(activeProviderId), [activeProviderId]);

  const updateSelected = (field: keyof SpeechToTextProvider, value: string) => {
    if (!selected) return;
    setProviders((current) => current.map((provider) => provider.id === selected.id ? { ...provider, [field]: value } : provider));
  };

  const addCustom = () => {
    const id = `custom_${Date.now()}`;
    setProviders((current) => [...current, customProvider(id, t("settings.advanced.sttApi.customProfile"))]);
    setSelectedId(id);
    setShowAdvanced(true);
  };

  const removeCustom = () => {
    if (!selected?.id.startsWith("custom_")) return;
    const next = providers.filter((provider) => provider.id !== selected.id);
    setProviders(next);
    setSelectedId(next[0]?.id ?? "groq");
    void commands.changeSttApiKeySetting(selected.id, "");
  };

  const save = async () => {
    if (!selected) return;
    if (!selected.endpoint.trim() || !selected.model.trim()) {
      notify({ title: t("settings.advanced.sttApi.endpointModelRequired") });
      return;
    }
    setSaving(true);
    try {
      await updateSetting("speech_to_text_providers", providers);
      await updateSetting("active_stt_provider_id", selectedId);
      if (apiKey.trim()) {
        const result = await commands.changeSttApiKeySetting(selectedId, apiKey.trim());
        if (result.status === "error") throw new Error(result.error);
        setApiKey("");
      }
      notify({ title: t("settings.advanced.sttApi.saved"), level: "success" });
    } catch (error) {
      notify({ title: t("settings.advanced.sttApi.saveError"), detail: error instanceof Error ? error.message : String(error) });
    } finally {
      setSaving(false);
    }
  };

  return <SettingContainer title={t("settings.advanced.sttApi.title")} description={t("settings.advanced.sttApi.description")} descriptionMode="inline" layout="stacked" grouped>
    <ToggleSwitch checked={enabled} onChange={(value) => updateSetting("stt_api_enabled", value)} isUpdating={isUpdating("stt_api_enabled")} label={t("settings.advanced.sttApi.enabledTitle")} description={t("settings.advanced.sttApi.enabledDescription")} descriptionMode="inline" grouped />
    <div className="space-y-3">
      <div className="flex flex-wrap items-center gap-2">
        <label htmlFor="raddictate-stt-provider" className="text-sm">{t("settings.advanced.sttApi.provider")}</label>
        <select id="raddictate-stt-provider" value={selected?.id ?? ""} onChange={(event) => { setSelectedId(event.target.value); setApiKey(""); }} disabled={saving} className="min-w-52 rounded-md border border-mid-gray/50 bg-background-ui px-2 py-1.5 text-sm">
          {providers.map((provider) => <option key={provider.id} value={provider.id}>{provider.label}</option>)}
        </select>
        <Button type="button" size="sm" variant="secondary" disabled={saving || providers.length >= 32} onClick={addCustom}>{t("settings.advanced.sttApi.addCustom")}</Button>
        {selected?.id.startsWith("custom_") && <Button type="button" size="sm" variant="danger-ghost" disabled={saving || providers.length <= 1} onClick={removeCustom}>{t("settings.advanced.sttApi.removeCustom")}</Button>}
      </div>
      {selected && <>
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <label className="space-y-1 text-xs text-mid-gray">{t("settings.advanced.sttApi.profileName")}<Input value={selected.label} maxLength={80} disabled={saving} onChange={(event) => updateSelected("label", event.target.value)} /></label>
          <label className="space-y-1 text-xs text-mid-gray">{t("settings.advanced.sttApi.model")}<Input value={selected.model} maxLength={200} disabled={saving} onChange={(event) => updateSelected("model", event.target.value)} /></label>
        </div>
        <label className="block space-y-1 text-xs text-mid-gray">{t("settings.advanced.sttApi.endpoint")}<Input value={selected.endpoint} maxLength={2048} disabled={saving} onChange={(event) => updateSelected("endpoint", event.target.value)} /></label>
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <label className="space-y-1 text-xs text-mid-gray">{t("settings.advanced.sttApi.apiKey")}<Input type="password" autoComplete="off" value={apiKey} placeholder={savedKeyExists ? t("settings.advanced.sttApi.keySaved") : t("settings.advanced.sttApi.keyPlaceholder")} disabled={saving} onChange={(event) => setApiKey(event.target.value)} /></label>
          <label className="space-y-1 text-xs text-mid-gray">{t("settings.advanced.sttApi.language")}<Input value={selected.language} placeholder={t("settings.advanced.sttApi.languagePlaceholder")} disabled={saving} onChange={(event) => updateSelected("language", event.target.value)} /></label>
        </div>
        {selected.id === "elevenlabs" && <p className="text-xs text-amber-600">{t("settings.advanced.sttApi.elevenLabsKeytermsNote")}</p>}
        {selected.id === "omi" && <div className="space-y-1 text-xs text-mid-gray">
          <label htmlFor="raddictate-omi-mode" className="block text-sm">{t("settings.advanced.sttApi.omiMode")}</label>
          <select id="raddictate-omi-mode" value={omiMode} disabled={isUpdating("omi_dictation_mode")} onChange={(event) => updateSetting("omi_dictation_mode", event.target.value as OmiDictationMode)} className="w-full max-w-xs rounded-md border border-mid-gray/50 bg-background-ui px-3 py-2 text-sm">
            <option value="literal">{t("settings.advanced.sttApi.omiModeLiteral")}</option>
            <option value="formatted">{t("settings.advanced.sttApi.omiModeFormatted")}</option>
            <option value="conversation">{t("settings.advanced.sttApi.omiModeConversation")}</option>
          </select>
          <p>{t(`settings.advanced.sttApi.omiModeHelp.${omiMode}`)}</p>
          {omiMode !== "conversation" && <p>{t("settings.advanced.sttApi.omiVocabularyNote")}</p>}
          {omiLanguageUnsupported && <p className="text-amber-600">{t("settings.advanced.sttApi.omiLanguageWarning")}</p>}
        </div>}
        <details open={showAdvanced} onToggle={(event) => setShowAdvanced(event.currentTarget.open)} className="rounded-md border border-mid-gray/20 p-3">
          <summary className="cursor-pointer text-sm">{t("settings.advanced.sttApi.advancedSettings")}</summary>
          <div className="mt-3 grid grid-cols-1 gap-3 sm:grid-cols-2">
            {([
              ["auth_header", "authHeader"], ["auth_prefix", "authPrefix"], ["file_field", "fileField"], ["model_field", "modelField"],
              ["language_field", "languageField"], ["response_format_field", "responseFormatField"], ["response_format", "responseFormat"],
              ["response_text_field", "responseTextField"], ["vocabulary_field", "vocabularyField"],
            ] as const).map(([field, label]) => <label key={field} className="space-y-1 text-xs text-mid-gray">{t(`settings.advanced.sttApi.${label}`)}<Input value={selected[field]} disabled={saving} onChange={(event) => updateSelected(field, event.target.value)} /></label>)}
          </div>
          <p className="mt-2 text-xs text-mid-gray">{t("settings.advanced.sttApi.authHelp")}</p>
        </details>
      </>}
      <ToggleSwitch checked={getSetting("stt_api_vocabulary_correction_enabled") ?? true} onChange={(value) => updateSetting("stt_api_vocabulary_correction_enabled", value)} disabled={!enabled} isUpdating={isUpdating("stt_api_vocabulary_correction_enabled")} label={t("settings.advanced.sttApi.vocabularyCorrectionTitle")} description={t("settings.advanced.sttApi.vocabularyCorrectionDescription")} descriptionMode="inline" />
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p className="max-w-xl text-xs text-mid-gray">{t("settings.advanced.sttApi.privacyNote")}</p>
        <Button type="button" disabled={saving || !dirty || !selected} onClick={() => void save()}>{saving ? t("settings.advanced.sttApi.saving") : t("settings.advanced.sttApi.save")}</Button>
      </div>
    </div>
  </SettingContainer>;
};
