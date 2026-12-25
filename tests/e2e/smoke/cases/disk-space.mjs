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
    await waitFor(() => browser.execute(() => !document.querySelector(".disk-map")), { label: "explorer closed" });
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
  await waitFor(() => browser.execute(() => !document.querySelector(".disk-map")), { label: "explorer closed" });
  await waitFor(() => browser.execute(() => document.activeElement?.dataset.panelId === "left"),
    { label: "closing the explorer restores listing focus" });
  await pressPanelKey(browser, "left", "Home");
  await pressPanelKey(browser, "left", " ");
  const crowded = backendPath("a", "src", "disk-crowded");
  fs.mkdirSync(hostPath(crowded), { recursive: true });
  for (let i = 0; i < 1601; i++) {
    // Four equal tiles in both July and Audio give us a 2 × 2 navigation fixture.
    const july = i >= 1597;
    const file = hostPath(crowded + "/clip-" + i + (july ? ".wav" : i % 2 ? ".mov" : ".jpg"));
    fs.writeFileSync(file, "x");
    const date = new Date(july ? "2025-07-15" : i < 801 ? "2024-06-01" : "2025-06-01");
    fs.utimesSync(file, date, date);
  }
  await goToPanelPath(browser, observer, "left", crowded);
  const grouped = await open();
  const groupRow = '.disk-group.panel__row--cursor';
  await browser.$(groupRow).waitForDisplayed();
  await browser.$('.disk-group .disk-size i').waitForDisplayed();
  await browser.saveScreenshot(path.join(artifactsDir, "screenshots", "disk-groups.png"));
  await pressPanelKey(browser, grouped, "Delete");
  await browser.$('[data-testid="operation-dialog"]').waitForExist({ reverse: true });
  await pressPanelKey(browser, grouped, "Enter");
  await waitFor(() => browser.execute(() => document.querySelector(".disk-group")?.textContent.includes("Files 1")), { label: "same-day ranges" });
  await pressPanelKey(browser, grouped, "Enter");
  await browser.$(".panel--focused .panel__row--cursor[data-entry-name] .disk-size").waitForDisplayed();
  await pressPanelKey(browser, grouped, "Backspace");
  await browser.$(groupRow).waitForDisplayed();
  await pressPanelKey(browser, grouped, "Backspace");
  await waitFor(() => browser.execute(() => document.querySelector(".disk-group")?.textContent.includes("2024")), { label: "return to year overview" });
  await pressPanelKey(browser, grouped, "g", { alt: true });
  await waitFor(() => browser.execute(() => document.activeElement?.dataset.testid === "disk-mode"), { label: "keyboard grouping control" });
  async function enterGroup(name) {
    await waitFor(() => browser.execute(name => [...document.querySelectorAll(".disk-group")]
      .some(row => row.textContent.includes(name)), name), { label: "visible " + name });
    const index = await browser.execute(name => [...document.querySelectorAll(".disk-group")]
      .find(row => row.textContent.includes(name)).dataset.absIndex, name);
    await browser.$(`.disk-group[data-abs-index="${index}"]`).click();
    await waitFor(() => browser.execute(name => document.querySelector(".disk-group.panel__row--cursor")?.textContent.includes(name), name),
      { label: "selected " + name });
    await pressPanelKey(browser, grouped, "Enter");
  }
  async function checkArrows(group) {
    await cursor(grouped, "clip-1597.wav");
    for (const [key, index] of [["ArrowDown", 1598], ["ArrowUp", 1597], ["ArrowRight", 1599], ["ArrowLeft", 1597]]) {
      await pressPanelKey(browser, grouped, key);
      await cursor(grouped, "clip-" + index + ".wav");
    }
    await pressPanelKey(browser, grouped, "ArrowLeft");
    await pressPanelKey(browser, grouped, "ArrowUp");
    await pressPanelKey(browser, grouped, "ArrowRight");
    await cursor(grouped, "clip-1599.wav");
    await pressPanelKey(browser, grouped, "Backspace");
    await waitFor(() => browser.execute(name => document.querySelector(".disk-group.panel__row--cursor")?.textContent.includes(name), group),
      { label: "Backspace restores " + group });
  }
  await browser.$('[data-testid="disk-mode"]').selectByAttribute("value", "date");
  await enterGroup("2025");
  await enterGroup("July");
  await checkArrows("July");
  await browser.$('[data-testid="disk-mode"]').selectByAttribute("value", "type");
  await waitFor(() => browser.execute(() => document.querySelector(".disk-group")?.textContent.includes("Images")), { label: "grouped by type" });
  await browser.$('.disk-tile[data-category="Video"]').waitForDisplayed();
  await browser.$('.disk-tile[data-category="Images"]').waitForDisplayed();
  await enterGroup("Audio");
  await checkArrows("Audio");
  await browser.$('[data-testid="disk-mode"]').selectByAttribute("value", "flat");
  await browser.$(groupRow).waitForExist({ reverse: true });
  async function page(number, rank, count) {
    await waitFor(() => browser.execute((number, rank, count) => {
      const map = document.querySelector(".disk-map");
      const row = map?.closest(".panel").querySelector(".panel__row--cursor");
      return document.querySelector('[data-testid="disk-page"]')?.value === String(number)
        && row?.dataset.absIndex === String(rank)
        && map.querySelectorAll(".disk-tile").length === count
        && !map.querySelector(".disk-tile:disabled")
        && map.querySelector('.disk-tile[aria-current="true"] strong')?.textContent === row.dataset.entryName;
    }, number, rank, count), { label: `flat page ${number} tracks absolute index ${rank}` });
  }
  await page(1, 0, 200);
  await browser.$('[data-testid="disk-next"]').click();
  await page(2, 200, 200);
  await pressPanelKey(browser, grouped, "PageUp", { alt: true });
  await page(1, 0, 200);
  await pressPanelKey(browser, grouped, "PageDown", { alt: true });
  await page(2, 200, 200);
  await browser.saveScreenshot(path.join(artifactsDir, "screenshots", "disk-page.png"));
  const input = await browser.$('[data-testid="disk-page"]');
  await input.click();
  await browser.keys("6");
  await browser.keys("Enter");
  await page(6, 1000, 200);
  // Scroll without moving the cursor. The map must stay put until a row is selected.
  await browser.execute(() => {
    const list = document.querySelector(".disk-map").closest(".panel").querySelector(".panel__list");
    list.scrollTop = 199 * list.querySelector(".panel__row").getBoundingClientRect().height;
  });
  const boundary = '.panel--focused .panel__row[data-abs-index="199"] .panel__name';
  await browser.$(boundary).waitForDisplayed();
  if ((await input.getValue()) !== "6") throw new Error("scroll changed the map page");
  await browser.$(boundary).click();
  await page(1, 199, 200);
  await browser.$('.panel--focused .panel__row[data-abs-index="200"] .panel__name').click();
  await page(2, 200, 200);
  await pressPanelKey(browser, grouped, "End");
  await page(9, 1600, 1);
  const last = await browser.$(".panel--focused .panel__row--cursor").getAttribute("data-entry-name");
  fs.unlinkSync(hostPath(crowded + "/" + last));
  await pressPanelKey(browser, grouped, "r");
  await page(8, 1599, 200);
  await pressPanelKey(browser, grouped, "Home");
  await page(1, 0, 200);
  await close(grouped);
  console.log("PASS disk space explorer");
}
