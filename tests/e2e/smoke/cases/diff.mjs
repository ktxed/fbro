import fs from "node:fs";
import { execFileSync } from "node:child_process";
import { backendPath, hostPath, composeFiles } from "../config.mjs";
import { goToPanelPath, waitForMainWindow } from "../browser.mjs";
import { waitFor } from "../wait.mjs";

export async function runDiffFlow(browser, observer) {
  const originalPath = observer.state.panels.left.path;
  const mainUrl = await browser.getUrl();
  const repo = backendPath("a", "diff-scroll");
  fs.mkdirSync(hostPath(repo), { recursive: true });
  execFileSync("git", ["-C", hostPath(repo), "init", "-q"]);
  fs.writeFileSync(hostPath(`${repo}/new.txt`), "new file line\n".repeat(300));
  await goToPanelPath(browser, observer, "left", repo);
  await observer.waitForEntry("left", "new.txt", "file");
  const sessionIds = () => [...execFileSync("docker", ["compose", ...composeFiles.flatMap(file => ["-f", file]),
    "logs", "--no-color", "fbro-a"], { encoding: "utf8" })
    .matchAll(/GetCompareDiff scope=null args=\{"requestId":"([^"]+)"\}/g)].map(match => match[1]);
  const previousIds = new Set(sessionIds());
  observer.sendIntent("GitViewDiff", undefined, { panelId: "left", targetPath: `${repo}/new.txt` });
  let requestId;
  try {
    // Native windows open in the backend container. Reuse its real compare
    // session in the host WebDriver window, as the viewer smoke flow does.
    await waitFor(() => {
      requestId = sessionIds().find(id => !previousIds.has(id));
      return !!requestId;
    }, { timeout: 15_000, label: "new-file diff session" });
    await browser.url(`${mainUrl.split("?")[0]}?diff=1&request=${encodeURIComponent(requestId)}`);
    await browser.$('[data-diff-row="299"]').waitForExist({ timeout: 10_000 });
    for (const mode of ["s", "u"]) {
      await browser.keys(mode);
      await browser.keys("Home");
      const position = () => browser.execute(() => {
        const left = document.querySelector('[data-testid="diff-split-left"]');
        const right = document.querySelector('[data-testid="diff-split-right"]');
        return { top: (left ?? document.querySelector(".diff-viewer__body")).scrollTop,
          right: right?.scrollTop };
      });
      await browser.keys("ArrowDown");
      await waitFor(async () => (await position()).top > 0,
        { timeout: 3000, label: `${mode} Down scrolls a whole new file` });
      const down = await position();
      if (mode === "s" && down.top !== down.right) throw new Error("Diff panes lost scroll synchronization");
      await browser.keys("ArrowUp");
      await waitFor(async () => (await position()).top < down.top,
        { timeout: 3000, label: `${mode} Up scrolls a whole new file` });
    }
    // The loop ended in unified view: a freshly opened diff window keeps it.
    await browser.url(`${mainUrl.split("?")[0]}?diff=1&request=${encodeURIComponent(requestId)}`);
    await browser.$('[data-diff-row="299"]').waitForExist({ timeout: 10_000 });
    await waitFor(async () => !(await browser.$('[data-testid="diff-split-left"]').isExisting()),
      { timeout: 5000, label: "diff window reopens in the saved unified view" });
    await browser.keys("s"); // restore the default for later runs
    await browser.$('[data-testid="diff-split-left"]').waitForExist({ timeout: 5000 });
    for (const mode of ["s", "u"]) {
      await browser.keys(mode);
      await browser.keys("f");
      const input = browser.$('[data-testid="viewer-find-input"]');
      await input.waitForExist({ timeout: 3000 });
      // Letters typed into the bar are text, not diff shortcuts (w = word wrap).
      // Reopening selects the previous query ("zzz"), so typing replaces it.
      await browser.keys("new file");
      const count = () => browser.$(".viewer__find-count").getText();
      const active = () => browser.execute(() => document.querySelectorAll(".viewer__find-match--active").length);
      await waitFor(async () => (await count()) === "1 / 300", { timeout: 3000, label: `${mode} find counts matches` });
      if (await browser.$(".diff-viewer--wrap").isExisting()) throw new Error("Typing in diff find toggled word wrap");
      await browser.keys("Enter");
      await waitFor(async () => (await count()) === "2 / 300", { timeout: 3000, label: `${mode} Enter selects next match` });
      await browser.keys(["Shift", "Enter"]);
      await waitFor(async () => (await count()) === "1 / 300", { timeout: 3000, label: `${mode} Shift+Enter selects previous match` });
      if ((await active()) !== 1) throw new Error("Diff find must mark exactly one active match");
      await browser.keys("zzz");
      await waitFor(async () => (await count()) === "No matches", { timeout: 3000, label: `${mode} find reports no matches` });
      await browser.keys("Escape");
      await waitFor(async () => !(await input.isExisting()), { timeout: 3000, label: `${mode} Escape closes find first` });
      if (!(await browser.$('[data-testid="diff-viewer"]').isExisting())) throw new Error("Escape closed the diff window instead of find");
    }
    await browser.keys("s");
  } finally {
    if (requestId) observer.sendIntent("CloseCompareWindow", undefined, { requestId, label: `diff-${requestId}` });
    await browser.url(mainUrl);
    await waitForMainWindow(browser, "diff smoke return");
    await goToPanelPath(browser, observer, "left", originalPath);
  }
}
