import React, { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import type { MedicalMarkerRule } from "@/bindings";
import { useSettings } from "../../hooks/useSettings";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";
import { SettingContainer } from "../ui/SettingContainer";
import { ToggleSwitch } from "../ui/ToggleSwitch";

interface MedicalMarkerRulesProps {
  descriptionMode?: "inline" | "tooltip";
  grouped?: boolean;
}

const isMarker = (value: string) => {
  const marker = value.trim();
  if (marker.length < 3 || marker.length > 100) return false;
  if (/^\{[^{}]+\}$/.test(marker)) return marker.slice(1, -1).trim().length > 0;
  if (/^\[[^\[\]]+\]$/.test(marker)) return marker.slice(1, -1).trim().length > 0;
  return false;
};

const normalizeMarker = (value: string) => {
  const marker = value.trim().replace(/\s+/g, " ").toLocaleLowerCase("en-US");
  if (marker.startsWith("{") && marker.endsWith("}")) {
    return `{${marker.slice(1, -1).trim()}}`;
  }
  if (marker.startsWith("[") && marker.endsWith("]")) {
    return `[${marker.slice(1, -1).trim()}]`;
  }
  return marker;
};

export const MedicalMarkerRules: React.FC<MedicalMarkerRulesProps> = ({
  descriptionMode = "inline",
  grouped = false,
}) => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, resetSetting, isUpdating, isLoading } =
    useSettings();
  const markerProcessingEnabled = getSetting("medical_marker_processing_enabled") ?? true;
  const savedRules = getSetting("medical_marker_rules") ?? [];
  const savedRulesJson = JSON.stringify(savedRules);
  const [draftRules, setDraftRules] = useState<MedicalMarkerRule[]>(savedRules);
  const [newMarker, setNewMarker] = useState("");
  const [newReplacement, setNewReplacement] = useState("");
  const [rulesExpanded, setRulesExpanded] = useState(false);

  useEffect(() => {
    setDraftRules(JSON.parse(savedRulesJson) as MedicalMarkerRule[]);
  }, [savedRulesJson]);

  const updating = isUpdating("medical_marker_rules");
  const dirty = JSON.stringify(draftRules) !== savedRulesJson;
  const normalizedMarkers = draftRules.map((rule) =>
    normalizeMarker(rule.marker),
  );
  const invalidMarkerRule = draftRules.some((rule) => !isMarker(rule.marker));
  const invalidReplacement = draftRules.some(
    (rule) => rule.replacement.length > 2000,
  );
  const invalidExistingRule = invalidMarkerRule || invalidReplacement;
  const duplicateRules =
    new Set(normalizedMarkers).size !== normalizedMarkers.length;
  const canAdd =
    isMarker(newMarker) &&
    !normalizedMarkers.includes(normalizeMarker(newMarker)) &&
    draftRules.length < 200 &&
    newReplacement.length <= 2000;
  const canSave =
    dirty &&
    !invalidExistingRule &&
    !duplicateRules &&
    draftRules.length <= 200 &&
    !updating &&
    !isLoading;

  const editRule = (
    index: number,
    field: keyof MedicalMarkerRule,
    value: string,
  ) => {
    setDraftRules((current) =>
      current.map((rule, ruleIndex) =>
        ruleIndex === index ? { ...rule, [field]: value } : rule,
      ),
    );
  };

  const addRule = () => {
    const marker = newMarker.trim();
    if (!canAdd) return;
    setDraftRules((current) => [
      ...current,
      { marker, replacement: newReplacement },
    ]);
    setNewMarker("");
    setNewReplacement("");
  };

  return (
    <SettingContainer
      title={t("settings.advanced.medicalMarkerRules.title")}
      description={t("settings.advanced.medicalMarkerRules.description")}
      descriptionMode={descriptionMode}
      grouped={grouped}
      layout="stacked"
    >
      <ToggleSwitch
        checked={markerProcessingEnabled}
        onChange={(value) => updateSetting("medical_marker_processing_enabled", value)}
        isUpdating={isUpdating("medical_marker_processing_enabled")}
        label={t("settings.advanced.medicalMarkerRules.enabledTitle")}
        description={t("settings.advanced.medicalMarkerRules.enabledDescription")}
        descriptionMode={descriptionMode}
        grouped={grouped}
      />
      <div className="flex justify-end">
        <Button
          type="button"
          variant="secondary"
          size="sm"
          aria-expanded={rulesExpanded}
          onClick={() => setRulesExpanded((expanded) => !expanded)}
        >
          {rulesExpanded ? t("settings.advanced.medicalMarkerRules.hideRules") : t("settings.advanced.medicalMarkerRules.showRules", { count: draftRules.length })}
        </Button>
      </div>
      {rulesExpanded && (
        <div className="space-y-3">
          <p className="text-xs text-mid-gray">
            {t("settings.advanced.medicalMarkerRules.help")}
          </p>
          {dirty && (
            <p role="status" className="text-xs text-amber-600">
              {t("settings.advanced.medicalMarkerRules.unsavedChanges")}
            </p>
          )}
          <div className="grid grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto] gap-2 text-xs font-medium text-mid-gray">
            <span>{t("settings.advanced.medicalMarkerRules.tableMarker")}</span>
            <span>{t("settings.advanced.medicalMarkerRules.tableReplacement")}</span>
            <span />
          </div>
          {draftRules.map((rule, index) => (
            <div
              key={index}
              className="grid grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto] items-center gap-2"
            >
              <Input
                aria-label={`Marker ${index + 1}`}
                value={rule.marker}
                onChange={(event) => editRule(index, "marker", event.target.value)}
                disabled={updating || isLoading}
                className="min-w-0 w-full"
              />
              <Input
                aria-label={`Replacement ${index + 1}`}
                value={rule.replacement}
                maxLength={2000}
                onChange={(event) =>
                  editRule(index, "replacement", event.target.value)
                }
                disabled={updating || isLoading}
                className="min-w-0 w-full"
              />
              <Button
                type="button"
                variant="danger-ghost"
                size="sm"
                aria-label={t("settings.advanced.medicalMarkerRules.delete")}
                title={t("settings.advanced.medicalMarkerRules.delete")}
                disabled={updating || isLoading}
                onClick={() =>
                  setDraftRules((current) =>
                    current.filter((_, ruleIndex) => ruleIndex !== index),
                  )
                }
              >
                {t("settings.advanced.medicalMarkerRules.delete")}
              </Button>
            </div>
          ))}
          <div className="border-t border-mid-gray/20 pt-3 space-y-2">
            <div className="grid grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto] gap-2">
              <Input
                value={newMarker}
                onChange={(event) => setNewMarker(event.target.value)}
                placeholder={t(
                  "settings.advanced.medicalMarkerRules.markerPlaceholder",
                )}
                aria-label={t(
                  "settings.advanced.medicalMarkerRules.markerPlaceholder",
                )}
                disabled={updating || isLoading}
                className="min-w-0 w-full"
              />
              <Input
                value={newReplacement}
                maxLength={2000}
                onChange={(event) => setNewReplacement(event.target.value)}
                placeholder={t(
                  "settings.advanced.medicalMarkerRules.replacementPlaceholder",
                )}
                aria-label={t(
                  "settings.advanced.medicalMarkerRules.replacementPlaceholder",
                )}
                disabled={updating || isLoading}
                className="min-w-0 w-full"
              />
              <Button
                type="button"
                size="sm"
                disabled={!canAdd || updating || isLoading}
                onClick={addRule}
              >
                {t("settings.advanced.medicalMarkerRules.add")}
              </Button>
            </div>
            {!canAdd && (
              <p className="text-xs text-mid-gray">
                {t("settings.advanced.medicalMarkerRules.addDisabledReason")}
              </p>
            )}
            {newMarker.trim() !== "" && !isMarker(newMarker) && (
              <p className="text-xs text-red-500">
                {t("settings.advanced.medicalMarkerRules.invalidMarker")}
              </p>
            )}
            {newMarker.trim() !== "" && normalizedMarkers.includes(normalizeMarker(newMarker)) && (
              <p className="text-xs text-red-500">
                {t("settings.advanced.medicalMarkerRules.duplicate")}
              </p>
            )}
            {invalidMarkerRule && (
              <p className="text-xs text-red-500">
                {t("settings.advanced.medicalMarkerRules.invalidMarker")}
              </p>
            )}
            {(invalidReplacement || newReplacement.length > 2000) && (
              <p className="text-xs text-red-500">
                {t("settings.advanced.medicalMarkerRules.replacementLimit")}
              </p>
            )}
            {duplicateRules && (
              <p className="text-xs text-red-500">
                {t("settings.advanced.medicalMarkerRules.duplicate")}
              </p>
            )}
            <div className="flex flex-wrap gap-2 pt-1">
              <Button
                type="button"
                disabled={!canSave || invalidExistingRule || duplicateRules}
                onClick={() => updateSetting("medical_marker_rules", draftRules)}
              >
                {t("settings.advanced.medicalMarkerRules.save")}
              </Button>
              <Button
                type="button"
                variant="secondary"
                disabled={updating || isLoading}
                onClick={() => resetSetting("medical_marker_rules")}
              >
                {t("settings.advanced.medicalMarkerRules.reset")}
              </Button>
            </div>
          </div>
        </div>
      )}
    </SettingContainer>
  );
};
