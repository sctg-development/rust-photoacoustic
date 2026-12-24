/**
 * @copyright Copyright (c) 2026 Ronan LE MEILLAT
 * @license AGPL-3.0-or-later
 *
 * PanelPage: front panel common to every analyzer of the range.
 *
 * The drawing is not written here. It is a web component that the instrument itself provides, so
 * that all the analyzers look the same and the page always understands the data it receives. This
 * file only signs in, reads the data and hands them over.
 */
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { useAuth } from "../authentication";
import { useGenerixConfig } from "../authentication/providers/generix-config";
import DefaultLayout from "../layouts/default";

/** Milliseconds between two readings: the gas does not change faster. */
const PERIOD_MS = 2000;
/** Readings between two trends, which gain one point per minute. */
const HISTORY_EVERY = 30;

/** Properties of the component `<analyzer-panel>` that this page fills. */
interface AnalyzerPanelElement extends HTMLElement {
  panel: unknown;
  history: unknown;
}

export default function PanelPage() {
  const { t, i18n } = useTranslation();
  const { getJson } = useAuth();
  const { config } = useGenerixConfig();
  const holder = useRef<HTMLDivElement>(null);
  const [failed, setFailed] = useState(false);

  // `getJson` is a new function at each rendering. Through a reference, it does not restart the
  // readings each time.
  const read = useRef(getJson);

  read.current = getJson;
  const api = config?.api_base_url;

  useEffect(() => {
    if (!api || !holder.current) return;
    const view = document.createElement(
      "analyzer-panel",
    ) as AnalyzerPanelElement;

    // A new component for a new instrument: values of two of them must never be mixed.
    holder.current.replaceChildren(view);
    // Reactions to a page that is left while a reading is in progress.
    let stopped = false;
    let timer = 0;

    const refresh = async (turn: number) => {
      let next = turn + 1;

      try {
        view.panel = await read.current(`${api}/panel`);
        if (turn % HISTORY_EVERY === 0) {
          view.history = await read.current(`${api}/panel/history`);
        }
      } catch {
        // The component says by itself that nothing arrives any more. The trend is asked again as
        // soon as the instrument answers.
        next = 0;
      }
      // The page may have been left during the reading.
      if (!stopped) {
        timer = window.setTimeout(() => refresh(next), PERIOD_MS);
      }
    };

    // Not in the bundle: only the instrument knows which version matches its data.
    import(/* @vite-ignore */ `${api}/panel/assets/analyzer-panel.js`)
      .then(() => {
        setFailed(false);
        if (!stopped) refresh(0);
      })
      .catch(() => setFailed(true));

    return () => {
      stopped = true;
      window.clearTimeout(timer);
    };
  }, [api]);

  useEffect(() => {
    // The component knows English, French and Chinese, and shows English for the others.
    holder.current?.firstElementChild?.setAttribute("lang", i18n.language);
  }, [api, i18n.language]);

  useEffect(() => {
    // The switch of the menu writes the theme on the root element and tells nobody: it is watched.
    const root = document.documentElement;
    const follow = () =>
      holder.current?.firstElementChild?.setAttribute(
        "theme",
        root.classList.contains("dark") ? "dark" : "light",
      );
    const observer = new MutationObserver(follow);

    follow();
    observer.observe(root, { attributeFilter: ["class"] });

    return () => observer.disconnect();
  }, [api]);

  return (
    <DefaultLayout>
      {failed && <p role="alert">{t("panel-unavailable")}</p>}
      <div ref={holder} />
    </DefaultLayout>
  );
}
