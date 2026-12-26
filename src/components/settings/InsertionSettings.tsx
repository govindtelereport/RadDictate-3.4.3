import React from "react";
import { useSettings } from "../../hooks/useSettings";
import { ToggleSwitch } from "../ui/ToggleSwitch";

interface Props {
  descriptionMode?: "inline" | "tooltip";
  grouped?: boolean;
}

type InsertionKey =
  | "follow_focus_insertion"
  | "direct_soft_line_break"
  | "smart_leading_space"
  | "medical_range_conversion_enabled";

const OPTIONS: { key: InsertionKey; label: string; description: string }[] = [
  {
    key: "follow_focus_insertion",
    label: "Follow focus while dictating",
    description:
      "Insert text into whichever window is active when it is ready. You can start the mic in one app, click into another (for example Word, then the PACS editor) and keep dictating; the caret is re-read in each new window.",
  },
  {
    key: "direct_soft_line_break",
    label: "New line = Shift+Enter (Direct paste)",
    description:
      "A spoken “new line” is typed as a soft line break so Word and web editors do not add a blank-looking gap. “New paragraph” still presses Enter.",
  },
  {
    key: "smart_leading_space",
    label: "Smart space before dictation",
    description:
      "Adds one space before the first word only when the character before the caret is a word character or closing punctuation. Never adds a space after a space, a new line or at the start of a field.",
  },
  {
    key: "medical_range_conversion_enabled",
    label: "Size ranges: “1 to 2 mm” → “1-2 mm”",
    description:
      "Turns a spoken range into a hyphenated one when a unit (mm, cm, ml, cc, HU, mg, %) follows. “From 5 to 8 mm” and “between …” are left as dictated.",
  },
];

export const InsertionSettings: React.FC<Props> = ({
  descriptionMode = "inline",
  grouped = true,
}) => {
  const { getSetting, updateSetting, isUpdating } = useSettings();
  return (
    <div className="space-y-1">
      {OPTIONS.map(({ key, label, description }) => (
        <ToggleSwitch
          key={key}
          checked={getSetting(key) ?? true}
          onChange={(value) => updateSetting(key, value)}
          isUpdating={isUpdating(key)}
          label={label}
          description={description}
          descriptionMode={descriptionMode}
          grouped={grouped}
        />
      ))}
    </div>
  );
};
