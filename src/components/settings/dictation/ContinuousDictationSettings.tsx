import React, { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useSettings } from "../../../hooks/useSettings";
import { Input } from "../../ui/Input";
import { SettingContainer } from "../../ui/SettingContainer";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { ToggleSwitch } from "../../ui/ToggleSwitch";
import { notify } from "@/stores/noticeStore";

interface Props {
  descriptionMode?: "inline" | "tooltip";
  grouped?: boolean;
}

// The pause slider shows the range that suits dictation; the stored value may
// still be anything the backend accepts (100–3000 ms).
const PAUSE_MIN = 300;
const PAUSE_MAX = 2000;
const PAUSE_STEP = 50;
const PAUSE_TICKS = [600, 800, 1000, 1200];
const PAUSE_UNIT = "ms";

type NumericKey = "medasr_min_speech_ms" | "medasr_max_segment_s";
const limits: Record<NumericKey, { min: number; max: number }> = {
  medasr_min_speech_ms: { min: 100, max: 5000 },
  medasr_max_segment_s: { min: 5, max: 120 },
};

export const ContinuousDictationSettings: React.FC<Props> = ({
  descriptionMode = "inline",
  grouped = true,
}) => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating, isLoading } = useSettings();
  const storedPause = getSetting("medasr_pause_ms") ?? 1000;
  const [pauseDraft, setPauseDraft] = useState<number>(storedPause);
  const [drafts, setDrafts] = useState<Record<NumericKey, string>>({
    medasr_min_speech_ms: String(getSetting("medasr_min_speech_ms") ?? 800),
    medasr_max_segment_s: String(getSetting("medasr_max_segment_s") ?? 20),
  });

  useEffect(() => setPauseDraft(storedPause), [storedPause]);
  useEffect(
    () =>
      setDrafts({
        medasr_min_speech_ms: String(getSetting("medasr_min_speech_ms") ?? 800),
        medasr_max_segment_s: String(getSetting("medasr_max_segment_s") ?? 20),
      }),
    [getSetting("medasr_min_speech_ms"), getSetting("medasr_max_segment_s")],
  );

  // The draft moves while the handle is dragged; the setting is written when
  // the drag (or keyboard move) ends, so dragging writes one value, not many.
  const commitPause = () => {
    if (
      !Number.isInteger(pauseDraft) ||
      pauseDraft < 100 ||
      pauseDraft > 3000
    ) {
      setPauseDraft(storedPause);
      return;
    }
    if (pauseDraft !== storedPause) {
      void updateSetting("medasr_pause_ms", pauseDraft);
    }
  };

  const commit = async (key: NumericKey) => {
    const value = Number(drafts[key]);
    if (
      !Number.isInteger(value) ||
      value < limits[key].min ||
      value > limits[key].max
    ) {
      notify({
        title: t("settings.advanced.medicalDictation.invalidValue", {
          min: limits[key].min,
          max: limits[key].max,
        }),
      });
      setDrafts((old) => ({
        ...old,
        [key]: String(getSetting(key) ?? limits[key].min),
      }));
      return;
    }
    await updateSetting(key, value);
  };

  const shownPause = Math.min(PAUSE_MAX, Math.max(PAUSE_MIN, pauseDraft));

  const numericSettings: {
    key: NumericKey;
    label: string;
    description: string;
    unit: string;
  }[] = [
    {
      key: "medasr_min_speech_ms",
      label: t("settings.dictation.minSpeechTitle"),
      description: t("settings.dictation.minSpeechDescription"),
      unit: "ms",
    },
    {
      key: "medasr_max_segment_s",
      label: t("settings.dictation.maxSegmentTitle"),
      description: t("settings.dictation.maxSegmentDescription"),
      unit: "s",
    },
  ];

  return (
    <div className="max-w-3xl w-full mx-auto space-y-6">
      <SettingsGroup title={t("settings.dictation.groupContinuous")}>
        <ToggleSwitch
          checked={getSetting("continuous_dictation_enabled") ?? true}
          onChange={(value) =>
            updateSetting("continuous_dictation_enabled", value)
          }
          isUpdating={isUpdating("continuous_dictation_enabled")}
          label={t("settings.dictation.continuousTitle")}
          description={t("settings.dictation.continuousDescription")}
          descriptionMode={descriptionMode}
          grouped={grouped}
        />
        <SettingContainer
          title={t("settings.dictation.pauseTitle")}
          description={t("settings.dictation.pauseDescription")}
          descriptionMode={descriptionMode}
          grouped={grouped}
          layout="stacked"
        >
          <div className="w-full">
            <div className="flex items-center gap-3">
              <input
                type="range"
                aria-label={t("settings.dictation.pauseTitle")}
                min={PAUSE_MIN}
                max={PAUSE_MAX}
                step={PAUSE_STEP}
                value={shownPause}
                disabled={isLoading || isUpdating("medasr_pause_ms")}
                onChange={(event) => setPauseDraft(Number(event.target.value))}
                onPointerUp={commitPause}
                onKeyUp={commitPause}
                onTouchEnd={commitPause}
                onBlur={commitPause}
                className="flex-grow h-2 rounded-lg appearance-none cursor-pointer focus:outline-none focus:ring-2 focus:ring-logo-primary disabled:opacity-50 disabled:cursor-not-allowed"
                style={{
                  background: `linear-gradient(to right, var(--color-background-ui) ${
                    ((shownPause - PAUSE_MIN) / (PAUSE_MAX - PAUSE_MIN)) * 100
                  }%, var(--color-line) ${
                    ((shownPause - PAUSE_MIN) / (PAUSE_MAX - PAUSE_MIN)) * 100
                  }%)`,
                }}
              />
              <span className="text-sm font-medium text-text w-16 text-end">
                {pauseDraft} {PAUSE_UNIT}
              </span>
            </div>
            <div className="relative h-4 mt-1">
              {PAUSE_TICKS.map((tick) => (
                <div
                  key={tick}
                  className="absolute -translate-x-1/2 flex flex-col items-center"
                  style={{
                    left: `${((tick - PAUSE_MIN) / (PAUSE_MAX - PAUSE_MIN)) * 100}%`,
                  }}
                >
                  <div className="w-px h-1.5 bg-line" />
                  <span className="text-[10px] text-mid-gray">{tick}</span>
                </div>
              ))}
            </div>
          </div>
        </SettingContainer>
        {numericSettings.map(({ key, label, description, unit }) => (
          <div
            key={key}
            className="grid grid-cols-[minmax(0,1fr)_140px] gap-3 items-center py-1"
          >
            <div>
              <label htmlFor={key} className="text-sm font-medium">
                {label}
              </label>
              <p className="text-xs text-mid-gray">{description}</p>
            </div>
            <div className="flex items-center gap-2">
              <Input
                id={key}
                type="number"
                min={limits[key].min}
                max={limits[key].max}
                step={1}
                className="w-full"
                value={drafts[key]}
                disabled={isLoading || isUpdating(key)}
                onChange={(event) =>
                  setDrafts((old) => ({ ...old, [key]: event.target.value }))
                }
                onBlur={() => void commit(key)}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.currentTarget.blur();
                  }
                }}
              />
              <span className="text-xs text-mid-gray">{unit}</span>
            </div>
          </div>
        ))}
      </SettingsGroup>

      <SettingsGroup title={t("settings.dictation.groupCleanup")}>
        <ToggleSwitch
          checked={getSetting("medasr_strip_final_period") ?? true}
          onChange={(value) =>
            updateSetting("medasr_strip_final_period", value)
          }
          isUpdating={isUpdating("medasr_strip_final_period")}
          label={t("settings.dictation.stripPeriodTitle")}
          description={t("settings.dictation.stripPeriodDescription")}
          descriptionMode={descriptionMode}
          grouped={grouped}
        />
        <ToggleSwitch
          checked={getSetting("medasr_number_conversion_enabled") ?? true}
          onChange={(value) =>
            updateSetting("medasr_number_conversion_enabled", value)
          }
          isUpdating={isUpdating("medasr_number_conversion_enabled")}
          label={t("settings.dictation.numberConversionTitle")}
          description={t("settings.dictation.numberConversionDescription")}
          descriptionMode={descriptionMode}
          grouped={grouped}
        />
      </SettingsGroup>
    </div>
  );
};
