import React from "react";
import RadDictateLogo from "../icons/RadDictateLogo";

interface MascotProps {
  /** Height in px. */
  size: number;
  /** Kept for compatibility with earlier call sites; the logo does not animate. */
  animation?: "wave" | "slap" | null;
}

/** The app logo, where the onboarding previously showed a mascot. */
export const Mascot: React.FC<MascotProps> = ({ size }) => (
  <span
    style={{ height: size }}
    className="inline-flex select-none items-center justify-center"
  >
    <RadDictateLogo width={Math.round(size * 1.5)} />
  </span>
);
