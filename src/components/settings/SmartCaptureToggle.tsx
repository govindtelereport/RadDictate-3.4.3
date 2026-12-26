import React from "react";
import { useTranslation } from "react-i18next";
import { useSettings } from "../../hooks/useSettings";
import { SettingContainer } from "../ui/SettingContainer";
import { ToggleSwitch } from "../ui/ToggleSwitch";
import { ShortcutInput } from "./ShortcutInput";

export const SmartCaptureToggle: React.FC<{ descriptionMode?: "inline" | "tooltip"; grouped?: boolean }> = ({ descriptionMode = "tooltip", grouped = false }) => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating } = useSettings();
  return <>
    <SettingContainer title={t("smartCapture.settingTitle")} description={t("smartCapture.settingDescription")} descriptionMode={descriptionMode} grouped={grouped}>
      <ToggleSwitch checked={getSetting("smart_capture_enabled") ?? false} onChange={(value) => updateSetting("smart_capture_enabled", value)} isUpdating={isUpdating("smart_capture_enabled")} label={t("smartCapture.enable")} description={t("smartCapture.enableDescription")} descriptionMode={descriptionMode} grouped={grouped} />
      <ToggleSwitch checked={!(getSetting("smart_capture_clear_after_insert") ?? true)} onChange={(value) => updateSetting("smart_capture_clear_after_insert", !value)} isUpdating={isUpdating("smart_capture_clear_after_insert")} label={t("smartCapture.carryForward")} description={t("smartCapture.carryForwardDescription")} descriptionMode={descriptionMode} grouped={grouped} />
    </SettingContainer>
    <ShortcutInput shortcutId="smart_capture_toggle" grouped={grouped} />
  </>;
};
