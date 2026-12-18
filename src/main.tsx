import React from "react";
import ReactDOM from "react-dom/client";
import { App } from "./App";
import { DiffViewerApp } from "./components/DiffViewerApp";
import { ViewerApp } from "./components/ViewerApp";
import { applyZoom, DEFAULT_FONT_SIZE } from "./utils/zoom";
import type { ColorSchemeCatalog } from "./theme/colorSchemes";
import "./styles.css";
import throbberUrl from "./assets/win98-flag-throbber-64nn.gif";

declare global {
  interface Window {
    __FBRO_VIEWER_THEME__?: { background: string; catalog: ColorSchemeCatalog };
  }
}

const params = new URLSearchParams(window.location.search);

const root = ReactDOM.createRoot(document.getElementById("root")!);

if (params.get("diff") === "1") {
  root.render(
    <React.StrictMode>
      <DiffViewerApp
        requestId={params.get("request") ?? ""}
        windowLabel={params.get("label") ?? ""}
        initialColorScheme={params.get("colorScheme")}
      />
    </React.StrictMode>,
  );
} else if (params.get("viewer") === "1") {
  // Local text can arrive over HTTP before the viewer's WebSocket snapshot.
  const size = Number(params.get("fontSize"));
  const initialFontSize = Number.isInteger(size) && size >= 8 && size <= 24 ? size : DEFAULT_FONT_SIZE;
  applyZoom(initialFontSize);
  const sizeParam = params.get("size");
  root.render(
    <React.StrictMode>
      <ViewerApp
        path={params.get("path") ?? ""}
        sourceId={params.get("source") ?? ""}
        filename={params.get("name") ?? params.get("path")?.replace(/\\/g, "/").split("/").filter(Boolean).pop() ?? ""}
        windowLabel={params.get("label") ?? ""}
        panelId={params.get("panel") ?? ""}
        isLocal={params.get("local") === "1"}
        initialColorSchemeCatalog={window.__FBRO_VIEWER_THEME__?.catalog}
        initialFontSize={initialFontSize}
        nativeFileSize={sizeParam !== null ? Number(sizeParam) : null}
        initialColorScheme={params.get("colorScheme")}
        initialFindQuery={params.get("find")}
      />
    </React.StrictMode>,
  );
} else {
  // Only the main window renders panels. Warm the browser cache before a panel
  // can enter its loading state without touching viewer/compare webviews.
  const throbberPreload = document.createElement("link");
  throbberPreload.rel = "preload";
  throbberPreload.as = "image";
  throbberPreload.href = throbberUrl;
  document.head.appendChild(throbberPreload);

  root.render(
    <React.StrictMode>
      <App />
    </React.StrictMode>,
  );
}
