import React, { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { FolderOpen, RefreshCw } from "lucide-react";
import { commands, type PostProcessProvider } from "@/bindings";

import { Dropdown, type DropdownOption } from "../../ui/Dropdown";
import { SettingContainer, SettingsGroup, Textarea } from "@/components/ui";
import { Input } from "../../ui/Input";
import { useSettings } from "../../../hooks/useSettings";

/**
 * The report-generation side of the template manager: where templates live,
 * the provider and model that write reports (kept separate from the cheaper
 * AI-polish model), the standing rules, and one extra instruction.
 */
export const ReportTemplatesSettings: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting, updateSetting } = useSettings();
  const templatesDir = getSetting("report_templates_dir") || "";
  const rules = getSetting("report_generation_rules") || "";
  const instruction = getSetting("report_generation_instruction") || "";
  const providers = (getSetting("post_process_providers") ||
    []) as PostProcessProvider[];
  const polishProviderId = getSetting("post_process_provider_id") || "";
  const reportProviderId = getSetting("report_provider_id") || "";
  const reportModels = getSetting("report_models") || {};
  const polishModels = getSetting("post_process_models") || {};
  const activeProviderId = reportProviderId || polishProviderId;
  const activeProvider = providers.find(
    (provider) => provider.id === activeProviderId,
  );
  const polishModel = polishModels[activeProviderId] || "";
  const reportModel = reportModels[activeProviderId] || "";

  const [modelOptions, setModelOptions] = useState<string[]>([]);
  const [modelsState, setModelsState] = useState<
    "loading" | "ready" | "error"
  >("ready");

  // Request generation token: switching providers quickly must not let a
  // slow earlier response overwrite the active provider's model list.
  const fetchGeneration = React.useRef(0);

  // Fetch the provider's models. The whole call is try/caught: a rejected
  // IPC promise (backend down, transport error) must land in the error
  // state, never in an unhandled rejection with the list stuck "loading".
  const fetchModels = useCallback(async (providerId: string) => {
    if (!providerId) {
      setModelOptions([]);
      setModelsState("ready");
      return;
    }
    const generation = ++fetchGeneration.current;
    setModelsState("loading");
    try {
      const result = await commands.fetchPostProcessModels(providerId);
      if (generation !== fetchGeneration.current) return;
      if (result.status === "error") {
        setModelOptions([]);
        setModelsState("error");
        return;
      }
      setModelOptions(result.data);
      setModelsState("ready");
    } catch {
      if (generation !== fetchGeneration.current) return;
      setModelOptions([]);
      setModelsState("error");
    }
  }, []);

  // Reload the model list whenever the active provider changes. A missing
  // provider clears the list to the ready-empty state.
  useEffect(() => {
    void fetchModels(activeProviderId);
  }, [activeProviderId, fetchModels]);

  const providerOptions: DropdownOption[] = [
    {
      value: "",
      label: t("settings.reportTemplates.model.sameAsPolish", {
        provider: activeProvider?.label ?? polishProviderId,
      }),
    },
    // Apple Intelligence is a local dictation-side path with no chat
    // endpoint; report generation needs a cloud chat provider.
    ...providers
      .filter(
        (provider) => provider.id !== "apple_intelligence",
      )
      .map((provider) => ({
        value: provider.id,
        label: provider.label,
      })),
  ];

  const fallbackLabel = t(
    "settings.reportTemplates.model.sameModel",
    { model: polishModel || t("settings.reportTemplates.model.none") },
  );
  const modelChoices: DropdownOption[] =
    modelsState === "loading"
      ? [{ value: reportModel, label: t("settings.reportTemplates.model.loading") }]
      : [
          { value: "", label: fallbackLabel },
          ...Array.from(new Set([reportModel, ...modelOptions]))
            .filter(Boolean)
            .map((model) => ({ value: model, label: model })),
        ];

  return (
    <SettingsGroup title={t("settings.reportTemplates.title")}>
      <SettingContainer
        title={t("settings.reportTemplates.model.providerTitle")}
        description={t("settings.reportTemplates.model.description")}
        descriptionMode="tooltip"
        grouped={true}
        layout="horizontal"
      >
        <div className="flex items-center gap-2">
          <Dropdown
            options={providerOptions}
            selectedValue={reportProviderId}
            onSelect={(value) => updateSetting("report_provider_id", value)}
            className="w-64"
          />
        </div>
      </SettingContainer>
      <SettingContainer
        title={t("settings.reportTemplates.model.title")}
        description={t("settings.reportTemplates.model.description")}
        descriptionMode="tooltip"
        grouped={true}
        layout="horizontal"
      >
        <div className="flex items-center gap-2">
          <Dropdown
            options={modelChoices}
            selectedValue={reportModel}
            onSelect={(value) =>
              updateSetting("report_models", {
                providerId: activeProviderId,
                model: value,
              })
            }
            className="w-64"
          />
          <button
            type="button"
            onClick={() => void fetchModels(activeProviderId)}
            disabled={!activeProviderId || modelsState === "loading"}
            title={t("settings.reportTemplates.model.reload")}
            aria-label={t("settings.reportTemplates.model.reload")}
            className="shrink-0 rounded-md border border-slate-200 p-1.5 text-slate-500 hover:bg-slate-50 hover:text-slate-800 disabled:opacity-50"
          >
            <RefreshCw size={15} />
          </button>
        </div>
      </SettingContainer>
      <SettingContainer
        title={t("settings.reportTemplates.unaddressed.title")}
        description={t("settings.reportTemplates.unaddressed.description")}
        descriptionMode="tooltip"
        grouped={true}
        layout="horizontal"
      >
        <Dropdown
          options={[
            {
              value: "keep_template",
              label: t("settings.reportTemplates.unaddressed.keep"),
            },
            {
              value: "not_dictated",
              label: t("settings.reportTemplates.unaddressed.mark"),
            },
          ]}
          selectedValue={getSetting("report_unaddressed_lines") || "keep_template"}
          onSelect={(value) => updateSetting("report_unaddressed_lines", value)}
          className="w-64"
        />
      </SettingContainer>
      <SettingContainer
        title={t("settings.reportTemplates.folder.title")}
        description={t("settings.reportTemplates.folder.description")}
        descriptionMode="tooltip"
        grouped={true}
        layout="horizontal"
      >
        <div className="flex items-center gap-2">
          <Input
            type="text"
            placeholder={t("settings.reportTemplates.folder.placeholder")}
            value={templatesDir}
            onChange={(event) =>
              updateSetting("report_templates_dir", event.target.value)
            }
            className="w-64"
          />
          <button
            type="button"
            onClick={() => void commands.openReportTemplatesFolder()}
            title={t("settings.reportTemplates.folder.open")}
            aria-label={t("settings.reportTemplates.folder.open")}
            className="shrink-0 rounded-md border border-slate-200 p-1.5 text-slate-500 hover:bg-slate-50 hover:text-slate-800"
          >
            <FolderOpen size={15} />
          </button>
        </div>
      </SettingContainer>
      <SettingContainer
        title={t("settings.reportTemplates.rules.title")}
        description={t("settings.reportTemplates.rules.description")}
        descriptionMode="inline"
        grouped={true}
      >
        <Textarea
          value={rules}
          onChange={(event) =>
            updateSetting("report_generation_rules", event.target.value)
          }
          placeholder={t("settings.reportTemplates.rules.placeholder")}
          rows={7}
          className="w-full"
        />
      </SettingContainer>
      <SettingContainer
        title={t("settings.reportTemplates.instruction.title")}
        description={t("settings.reportTemplates.instruction.description")}
        descriptionMode="inline"
        grouped={true}
      >
        <Textarea
          value={instruction}
          onChange={(event) =>
            updateSetting("report_generation_instruction", event.target.value)
          }
          placeholder={t("settings.reportTemplates.instruction.placeholder")}
          rows={2}
          className="w-full"
        />
      </SettingContainer>
    </SettingsGroup>
  );
};
