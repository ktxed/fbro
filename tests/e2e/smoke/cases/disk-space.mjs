import fs from "node:fs";
import path from "node:path";
import { goToPanelPath, pressPanelKey, pressWindowKey } from "../browser.mjs";
import { artifactsDir, backendPath, hostPath } from "../config.mjs";
import { waitFor } from "../wait.mjs";

export async function runDiskSpaceFlow(browser, observer) {
  const root = backendPath("a", "src", "disk-space");
  fs.mkdirSync(hostPath(root + "/nested"), { recursive: true });
  fs.writeFileSync(hostPath(root + "/nested/child.bin"), Buffer.alloc(512));
  fs.writeFileSync(hostPath(root + "/large.bin"), Buffer.alloc(1024));
  fs.writeFileSync(hostPath(root + "/mid"), Buffer.alloc(170));
  for (let i = 0; i < 40; i++) fs.writeFileSync(hostPath(root + "/tiny-" + i), "x");
  await goToPanelPath(browser, observer, "left", root);

  async function open() {
    await pressWindowKey(browser, "p", { ctrl: true, shift: true });
    await browser.$('[data-modal-id="command-palette"] input').waitForExist();
    await browser.keys("disk space".split(""));
    await browser.keys("Enter");
    await browser.$('[data-testid="disk-tile"]').waitForExist();
    return browser.execute(() => document.querySelector(".disk-map").closest(".panel").dataset.panelId);
  }
  const cursor = (id, name) => waitFor(() => browser.execute((id, name) =>
    document.querySelector(`[data-panel-id="${id}"] .panel__row--cursor`)?.dataset.entryName === name,
  id, name), { label: `${id} points to ${name}` });
  async function close(id) {
    await pressPanelKey(browser, id, "w", { ctrl: true });
    await browser.$(".disk-map").waitForExist({ reverse: true });
  }
  const id = await open();
  await cursor(id, "large.bin");
  const scheme = observer.state.settings.general.colorScheme;
  try {
    for (const theme of ["fbro-dark", "daylight"]) {
      observer.sendIntent("SetGeneralOption", undefined, { key: "colorScheme", value: theme });
      await waitFor(() => browser.execute(theme => {
        const canvas = document.querySelector(".disk-map canvas");
        if (!canvas || document.querySelector(".app")?.dataset.colorScheme !== theme) return false;
        const ctx = canvas.getContext("2d");
        const pixel = x => ctx.getImageData(canvas.width * x, canvas.height / 2, 1, 1).data;
        const file = pixel(0.2), folder = pixel(0.7);
        return file[3] > 0 && folder[3] > 0 && file.toString() !== folder.toString();
      }, theme), { label: `distinct painted file and folder tiles in ${theme}` });
      await browser.saveScreenshot(path.join(artifactsDir, "screenshots", `disk-map-${theme}.png`));
    }
  } finally {
    observer.sendIntent("SetGeneralOption", undefined, { key: "colorScheme", value: scheme });
  }
  await pressPanelKey(browser, id, "ArrowDown", { ctrl: true });
  await cursor("right", "large.bin");
  // This tile occupies only 12% of the map but its name still fits.
  await browser.$(`[data-panel-id="${id}"] [data-entry-name="nested"] .panel__name`).click();
  await cursor(id, "nested");
  await pressPanelKey(browser, id, "ArrowRight");
  await cursor(id, "mid");
  await browser.$('.disk-map[data-zoomed="false"] .disk-tile[aria-current="true"] strong').waitForDisplayed();
  await pressPanelKey(browser, id, "End");
  await browser.$('.disk-map[data-zoomed="true"] .disk-tile[aria-current="true"] strong').waitForDisplayed();
  await waitFor(() => browser.execute(() => {
    const tile = document.querySelector('.disk-tile[aria-current="true"]');
    if (!tile || tile.offsetWidth < tile.parentElement.clientWidth * 0.24) return false;
    const { x, y, width, height } = tile.getBoundingClientRect();
    return document.elementFromPoint(x + width / 2, y + height / 2)?.closest("button") === tile;
  }), { label: "zoomed caption and pointer target agree" });
  await browser.saveScreenshot(path.join(artifactsDir, "screenshots", "disk-map-zoom.png"));
  await pressPanelKey(browser, id, "Home");
  await cursor(id, "large.bin");
  await pressPanelKey(browser, id, "ArrowRight");
  await browser.$('.disk-tile[aria-current="true"][title*="512"]').waitForExist();
  fs.writeFileSync(hostPath(root + "/nested/child.bin"), Buffer.alloc(640));
  await pressPanelKey(browser, id, "r");
  await browser.$('.disk-tile[aria-current="true"][title*="640"]').waitForExist();
  await pressPanelKey(browser, id, "ArrowLeft");
  await cursor(id, "large.bin");
  await pressPanelKey(browser, id, "ArrowRight");
  await cursor(id, "nested");
  await pressPanelKey(browser, id, "Enter");
  await cursor(id, "child.bin");
  await pressPanelKey(browser, id, "Backspace");
  await cursor(id, "nested");
  await pressPanelKey(browser, id, "ArrowDown", { ctrl: true });
  await cursor("right", "nested");
  await pressPanelKey(browser, id, "Delete");
  await browser.$('[data-command-id="file.delete.confirm"]').waitForDisplayed();
  await browser.keys("Escape");
  await browser.$('[data-testid="operation-dialog"]').waitForExist({ reverse: true });
  await cursor(id, "nested");
  await browser.$('[data-entry-name="large.bin"] [data-testid="disk-delete"]').click();
  await browser.$('[data-command-id="file.delete.confirm"]').waitForDisplayed();
  await browser.keys("Enter");
  await browser.$('[data-command-id="job.close"]').waitForDisplayed();
  await browser.keys("Enter");
  await browser.$('.disk-tile[title*="large.bin"]').waitForExist({ reverse: true });
  await cursor(id, "nested");
  await close(id);
  await cursor("left", "nested");
  await pressPanelKey(browser, "left", " ");
  await browser.$('[data-panel-id="left"] .panel__row--selected').waitForExist();
  const selected = await open();
  await cursor(selected, "child.bin");
  await browser.$('[data-testid="disk-close"]').click();
  await browser.$(".disk-map").waitForExist({ reverse: true });
  await waitFor(() => browser.execute(() => document.activeElement?.dataset.panelId === "left"),
    { label: "closing the explorer restores listing focus" });
  await pressPanelKey(browser, "left", "Home");
  await pressPanelKey(browser, "left", " ");
  console.log("PASS disk space explorer");
}
