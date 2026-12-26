/* eslint-disable i18next/no-literal-string -- RadDictate-specific options are intentionally not translated */
import React, { useEffect, useState } from "react";
import { useSettings } from "../../hooks/useSettings";
import { SettingContainer } from "../ui/SettingContainer";
import { Button } from "../ui/Button";

interface Props {
  descriptionMode?: "inline" | "tooltip";
  grouped?: boolean;
}

const parseTerms = (text: string): string[] =>
  text
    .split(/[\s,;]+/)
    .map((term) => term.trim())
    .filter(Boolean);

export const MedicalProtectedTerms: React.FC<Props> = ({
  descriptionMode = "inline",
  grouped = true,
}) => {
  const { getSetting, updateSetting, resetSetting, isUpdating } = useSettings();
  const saved = getSetting("medical_protected_terms") ?? [];
  const [draft, setDraft] = useState(saved.join("\n"));
  const [error, setError] = useState<string | null>(null);

  const savedKey = saved.join("\n");
  useEffect(() => {
    setDraft(savedKey);
  }, [savedKey]);

  const dirty = parseTerms(draft).join("\n") !== saved.join("\n");
  const busy = isUpdating("medical_protected_terms");

  const save = async () => {
    setError(null);
    try {
      await updateSetting("medical_protected_terms", parseTerms(draft));
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  };

  return (
    <SettingContainer
      title="Protected terms"
      description="Words and abbreviations whose exact casing is kept in every capitalisation mode, and restored when recognised in lowercase (ct → CT, ct-guided → CT-guided). One per line or separated by commas; hyphens and apostrophes are allowed."
      descriptionMode={descriptionMode}
      grouped={grouped}
      layout="stacked"
    >
      <textarea
        aria-label="Protected terms"
        className="w-full min-h-28 rounded-md border border-mid-gray/50 bg-background-ui px-3 py-2 text-sm font-mono"
        value={draft}
        onChange={(event) => setDraft(event.target.value)}
        spellCheck={false}
      />
      {error && <p className="text-xs text-red-500">{error}</p>}
      <div className="flex justify-end gap-2 pt-2">
        <Button
          type="button"
          variant="secondary"
          disabled={busy}
          onClick={() => void resetSetting("medical_protected_terms")}
        >
          Restore defaults
        </Button>
        <Button type="button" disabled={busy || !dirty} onClick={() => void save()}>
          Save
        </Button>
      </div>
    </SettingContainer>
  );
};
