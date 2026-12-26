import React from "react";
import { useTranslation } from "react-i18next";
import { useSettings } from "../../hooks/useSettings";
import { SettingContainer } from "../ui/SettingContainer";
import { ToggleSwitch } from "../ui/ToggleSwitch";

interface Props {
  descriptionMode?: "inline" | "tooltip";
  grouped?: boolean;
}

export const MedicalDictationSettings: React.FC<Props> = ({
  descriptionMode = "inline",
  grouped = false,
}) => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating } = useSettings();
  return (
    <div className="space-y-1">
      <ToggleSwitch
        checked={getSetting("medical_phrase_replacements_enabled") ?? true}
        onChange={(value) =>
          updateSetting("medical_phrase_replacements_enabled", value)
        }
        isUpdating={isUpdating("medical_phrase_replacements_enabled")}
        label={t("settings.advanced.medicalDictation.phraseEnabledTitle")}
        description={t(
          "settings.advanced.medicalDictation.phraseEnabledDescription",
        )}
        descriptionMode={descriptionMode}
        grouped={grouped}
      />
      <ToggleSwitch
        checked={
          getSetting("preserve_line_break_when_replacing_selected_text") ?? false
        }
        onChange={(value) =>
          updateSetting(
            "preserve_line_break_when_replacing_selected_text",
            value,
          )
        }
        isUpdating={isUpdating(
          "preserve_line_break_when_replacing_selected_text",
        )}
        label={t(
          "settings.advanced.medicalDictation.preserveSelectionLineBreakTitle",
        )}
        description={t(
          "settings.advanced.medicalDictation.preserveSelectionLineBreakDescription",
        )}
        descriptionMode={descriptionMode}
        grouped={grouped}
      />
      <ToggleSwitch
        checked={getSetting("medical_capitalization_enabled") ?? true}
        onChange={(value) =>
          updateSetting("medical_capitalization_enabled", value)
        }
        isUpdating={isUpdating("medical_capitalization_enabled")}
        label={t("settings.advanced.medicalDictation.capitalizationTitle")}
        description={t(
          "settings.advanced.medicalDictation.capitalizationDescription",
        )}
        descriptionMode={descriptionMode}
        grouped={grouped}
      />
      <SettingContainer
        title={t("settings.advanced.medicalDictation.initialCaseTitle")}
        description={t(
          "settings.advanced.medicalDictation.initialCaseDescription",
        )}
        descriptionMode={descriptionMode}
        grouped={grouped}
      >
        <select
          aria-label={t("settings.advanced.medicalDictation.initialCaseTitle")}
          className="w-full max-w-xs rounded-md border border-mid-gray/50 bg-background-ui px-3 py-2 text-sm"
          value={getSetting("medical_initial_capitalization_mode") ?? "smart"}
          disabled={isUpdating("medical_initial_capitalization_mode")}
          onChange={(event) =>
            updateSetting(
              "medical_initial_capitalization_mode",
              event.target.value as
                | "smart"
                | "uppercase"
                | "lowercase"
                | "leave_to_app",
            )
          }
        >
          <option value="smart">
            {t("settings.advanced.medicalDictation.initialCaseSmart")}
          </option>
          <option value="uppercase">
            {t("settings.advanced.medicalDictation.initialCaseUppercase")}
          </option>
          <option value="lowercase">
            {t("settings.advanced.medicalDictation.initialCaseLowercase")}
          </option>
          <option value="leave_to_app">
            {t("settings.advanced.medicalDictation.initialCaseLeave")}
          </option>
        </select>
      </SettingContainer>
      <ToggleSwitch
        checked={getSetting("medical_scrub_model_punctuation") ?? false}
        onChange={(value) =>
          updateSetting("medical_scrub_model_punctuation", value)
        }
        isUpdating={isUpdating("medical_scrub_model_punctuation")}
        label={t("settings.advanced.medicalDictation.scrubTitle")}
        description={t("settings.advanced.medicalDictation.scrubDescription")}
        descriptionMode={descriptionMode}
        grouped={grouped}
      />
    </div>
  );
};
