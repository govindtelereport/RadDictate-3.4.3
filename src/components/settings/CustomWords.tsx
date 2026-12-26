import React, { useState } from "react";
import { useTranslation } from "react-i18next";
import { notify } from "@/stores/noticeStore";
import { useSettings } from "../../hooks/useSettings";
import { isComposingKeyEvent } from "../../lib/utils/keyboard";
import { Input } from "../ui/Input";
import { Button } from "../ui/Button";
import { SettingContainer } from "../ui/SettingContainer";
import { ToggleSwitch } from "../ui/ToggleSwitch";

interface CustomWordsProps {
  descriptionMode?: "inline" | "tooltip";
  grouped?: boolean;
}

// Apostrophes stay: possessive names are common medical vocabulary
// ("Crohn's disease", "Bell's palsy", "Graves' disease").
const normalizeCustomWord = (word: string) =>
  word.replace(/[<>"]/g, "").replace(/\s+/g, " ").trim();

export const CustomWords: React.FC<CustomWordsProps> = React.memo(
  ({ descriptionMode = "tooltip", grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating } = useSettings();
    const [newWord, setNewWord] = useState("");
    const [editingWord, setEditingWord] = useState<string | null>(null);
    const [editedValue, setEditedValue] = useState("");
    const customWords = getSetting("custom_words") || [];
    const enabled = getSetting("custom_words_enabled") ?? true;
    const normalizedWord = normalizeCustomWord(newWord);

    const handleAddWord = () => {
      if (!normalizedWord || normalizedWord.length > 50) return;
      if (customWords.some((word) => word.toLocaleLowerCase("en-US") === normalizedWord.toLocaleLowerCase("en-US"))) {
        notify({ title: t("settings.advanced.customWords.duplicate", { word: normalizedWord }) });
        return;
      }
      void updateSetting("custom_words", [...customWords, normalizedWord]);
      setNewWord("");
    };

    const handleRemoveWord = (wordToRemove: string) => {
      void updateSetting("custom_words", customWords.filter((word) => word !== wordToRemove));
      if (editingWord === wordToRemove) {
        setEditingWord(null);
        setEditedValue("");
      }
    };

    const beginEditWord = (word: string) => {
      setEditingWord(word);
      setEditedValue(word);
    };

    const saveEditedWord = () => {
      if (editingWord === null) return;
      const normalized = normalizeCustomWord(editedValue);
      if (!normalized || normalized.length > 50) return;
      const duplicate = customWords.some(
        (word) => word !== editingWord && word.toLocaleLowerCase("en-US") === normalized.toLocaleLowerCase("en-US"),
      );
      if (duplicate) {
        notify({ title: t("settings.advanced.customWords.duplicate", { word: normalized }) });
        return;
      }
      void updateSetting("custom_words", customWords.map((word) => word === editingWord ? normalized : word));
      setEditingWord(null);
      setEditedValue("");
    };

    const handleKeyPress = (event: React.KeyboardEvent) => {
      // Enter that confirms an IME candidate adds no word.
      if (isComposingKeyEvent(event.nativeEvent)) return;
      if (event.key === "Enter") {
        event.preventDefault();
        handleAddWord();
      }
    };

    return (
      <>
        <ToggleSwitch
          checked={enabled}
          onChange={(value) => updateSetting("custom_words_enabled", value)}
          isUpdating={isUpdating("custom_words_enabled")}
          label={t("settings.advanced.customWords.enabledTitle")}
          description={t("settings.advanced.customWords.enabledDescription")}
          descriptionMode={descriptionMode}
          grouped={grouped}
        />
        <SettingContainer
          title={t("settings.advanced.customWords.title")}
          description={t("settings.advanced.customWords.description")}
          descriptionMode={descriptionMode}
          grouped={grouped}
        >
          <div className="flex items-center gap-2">
            <Input
              type="text"
              className="max-w-40"
              value={newWord}
              onChange={(event) => setNewWord(event.target.value)}
              onKeyDown={handleKeyPress}
              placeholder={t("settings.advanced.customWords.placeholder")}
              variant="compact"
              disabled={!enabled || isUpdating("custom_words")}
            />
            <Button
              onClick={handleAddWord}
              disabled={!normalizedWord || normalizedWord.length > 50 || !enabled || isUpdating("custom_words")}
              variant="primary"
              size="md"
            >
              {t("settings.advanced.customWords.add")}
            </Button>
          </div>

          {editingWord !== null && (
            <div className="mt-3 flex flex-wrap items-center gap-2 border-t border-line pt-3">
              <Input
                value={editedValue}
                maxLength={50}
                disabled={!enabled || isUpdating("custom_words")}
                aria-label={t("settings.advanced.customWords.editPlaceholder")}
                onChange={(event) => setEditedValue(event.target.value)}
              />
              <Button type="button" onClick={saveEditedWord} disabled={!normalizeCustomWord(editedValue) || normalizeCustomWord(editedValue).length > 50 || !enabled || isUpdating("custom_words")}>{t("settings.advanced.customWords.saveEdit")}</Button>
              <Button type="button" variant="secondary" onClick={() => { setEditingWord(null); setEditedValue(""); }}>{t("settings.advanced.customWords.cancelEdit")}</Button>
            </div>
          )}

          {customWords.length > 0 && (
            <div className={`mt-3 px-4 p-2 ${grouped ? "" : "rounded-lg border border-line"} flex flex-wrap gap-2`}>
              {customWords.map((word) => (
                <div key={word} className="inline-flex items-center gap-1 rounded-md border border-line-strong px-2 py-1">
                  <span className="text-sm">{word}</span>
                  <Button type="button" onClick={() => beginEditWord(word)} disabled={!enabled || isUpdating("custom_words")} variant="ghost" size="sm" aria-label={t("settings.advanced.customWords.edit", { word })}>{t("settings.advanced.customWords.editLabel")}</Button>
                  <Button type="button" onClick={() => handleRemoveWord(word)} disabled={!enabled || isUpdating("custom_words")} variant="danger-ghost" size="sm" aria-label={t("settings.advanced.customWords.remove", { word })}>{t("settings.advanced.customWords.removeLabel")}</Button>
                </div>
              ))}
            </div>
          )}
        </SettingContainer>
      </>
    );
  },
);
