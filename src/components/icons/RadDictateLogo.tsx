import React from "react";

/* Product name and creator attribution are intentional brand literals. */
/* eslint-disable i18next/no-literal-string */

interface RadDictateLogoProps {
  width?: number;
  height?: number;
  className?: string;
}

const RadDictateLogo: React.FC<RadDictateLogoProps> = ({ width = 160, height, className }) => (
  <div
    className={`inline-flex flex-col items-center justify-center select-none leading-none ${className ?? ""}`}
    style={{ width, minHeight: height }}
    role="img"
    aria-label="RadDictate by Dr Govind Indani"
  >
    <div className="text-[1.75rem] font-extrabold tracking-tight text-logo-primary">
      Rad<span className="text-text">Dictate</span>
    </div>
    <div className="mt-1 text-[0.58rem] font-medium tracking-[0.16em] text-mid-gray">
      BY DR GOVIND INDANI
    </div>
  </div>
);

/* eslint-enable i18next/no-literal-string */
export default RadDictateLogo;
