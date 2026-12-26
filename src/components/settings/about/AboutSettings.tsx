/* eslint-disable i18next/no-literal-string -- product/developer text is intentionally not translated */
import React, { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { getVersion } from "@tauri-apps/api/app";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { SettingContainer } from "../../ui/SettingContainer";
import { AppDataDirectory } from "../AppDataDirectory";
import { ShowWhatsNewOnUpdate } from "../ShowWhatsNewOnUpdate";
import { ThemeSelector } from "../ThemeSelector";
import { LogDirectory } from "../debug";

const DEVELOPER_BIO: string[] = [
  "Built by Dr. Govind Indani, a practicing radiologist from Chhatrapati Sambhajinagar, Maharashtra.",
  "What began as an attempt to fix everyday reporting friction in my own practice grew into independently building radiology apps from scratch—combining clinical experience, self-taught programming, and AI-assisted development, with no formal software engineering background.",
  "Everything I build follows one simple rule: technology should adapt to the radiologist’s workflow, not the other way around.",
];

const FEEDBACK_EMAIL = "govindindani@gmail.com";

export const AboutSettings: React.FC = () => {
  const { t } = useTranslation();
  const [version, setVersion] = useState("");

  useEffect(() => {
    const fetchVersion = async () => {
      try {
        const appVersion = await getVersion();
        setVersion(appVersion);
      } catch (error) {
        console.error("Failed to get app version:", error);
        setVersion("0.1.2");
      }
    };

    fetchVersion();
  }, []);

  return (
    <div className="max-w-3xl w-full mx-auto space-y-6">
      <SettingsGroup title={t("settings.about.title")}>
        <ThemeSelector descriptionMode="tooltip" grouped={true} />
        <SettingContainer
          title={t("settings.about.version.title")}
          description={t("settings.about.version.description")}
          grouped={true}
        >
          <span className="text-sm font-mono">v{version}</span>
        </SettingContainer>

        <ShowWhatsNewOnUpdate descriptionMode="tooltip" grouped={true} />

        <AppDataDirectory descriptionMode="tooltip" grouped={true} />
        <LogDirectory grouped={true} />
      </SettingsGroup>

      <SettingsGroup title="About Developer">
        <SettingContainer
          title="RadDictate by Dr Govind Indani"
          description={t("settings.about.productIdentity.description")}
          grouped={true}
          layout="stacked"
        >
          <div className="space-y-3 text-sm text-mid-gray">
            {DEVELOPER_BIO.map((paragraph) => (
              <p key={paragraph}>{paragraph}</p>
            ))}
            <p>
              Feedback, Bugs &amp; Feature Requests:{" "}
              <span className="select-text font-medium">{FEEDBACK_EMAIL}</span>
              <br />
              (Please omit any patient-identifiable information when sharing
              screenshots or examples.)
            </p>
          </div>
        </SettingContainer>
      </SettingsGroup>

      <SettingsGroup title={t("settings.about.acknowledgments.title")}>
        <SettingContainer
          title={t("settings.about.acknowledgments.ggml.title")}
          description={t("settings.about.acknowledgments.ggml.description")}
          grouped={true}
          layout="stacked"
        >
          <div className="text-sm text-ink-3">
            {t("settings.about.acknowledgments.ggml.details")}
          </div>
        </SettingContainer>
      </SettingsGroup>
    </div>
  );
};
