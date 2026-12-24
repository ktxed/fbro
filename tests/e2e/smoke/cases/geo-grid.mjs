import fs from "node:fs";
import path from "node:path";
import { clickEntry, goToPanelPath, longRightClickEntry, openPanelContextMenu, pressPanelKey, pressWindowKey } from "../browser.mjs";
import { artifactsDir, backendPath, hostPath } from "../config.mjs";
import { waitFor } from "../wait.mjs";

export async function runGeoGridFlow(browser, observer) {
  const root = backendPath("a", "src", "geo-grid");
  fs.mkdirSync(hostPath(root + "/nested"), { recursive: true });
  const photo = new URL("../fixtures/geo.jpg", import.meta.url);
  const longName = "a-20211010_162316-long-filename.jpg";
  for (const name of [longName, "b.jpg", "nested/c.jpg"]) fs.copyFileSync(photo, hostPath(root + "/" + name));
  fs.writeFileSync(hostPath(root + "/bad.jpg"), "invalid");
  const video = fs.readFileSync(new URL("../fixtures/geo.mov", import.meta.url));
  const location = video.indexOf("+45.9833+009.2500/");
  video.write("+45.9850+009.2500/", location, "ascii");
  fs.writeFileSync(hostPath(root + "/nearby.mov"), video);
  video.write("+00.0000+000.0000/", location, "ascii");
  fs.writeFileSync(hostPath(root + "/null-island.mov"), video);
  await goToPanelPath(browser, observer, "left", root);
  const old = observer.state.settings.general.geoMapStyle ?? "";
  const style = value => observer.sendIntent("SetGeneralOption", undefined, { key: "geoMapStyle", value });
  const online = process.env.FBRO_E2E_GEO_ONLINE === "1";
  style(online ? "" : "off");
  try {
    const showOnMap = '[data-contextual-operation="panel.show-on-map"]';
    for (const name of ["null-island.mov", "bad.jpg"]) {
      await clickEntry(browser, "left", name);
      await openPanelContextMenu(browser, "left");
      await browser.$('.context-menu[data-geo-available="false"]').waitForExist();
      if (await browser.$(showOnMap).isExisting()) throw new Error(`Unexpected Show on Map for ${name}`);
      await browser.keys("Escape");
    }
    // Two photos share a location. The video is at a separate location.
    for (const name of ["b.jpg", "nearby.mov"]) {
      if (name === "b.jpg") {
        await clickEntry(browser, "left", name);
        await openPanelContextMenu(browser, "left");
        await browser.$(showOnMap + " svg").waitForDisplayed();
        await browser.keys("ArrowDown");
        await browser.$(showOnMap + ".context-menu__item--active").waitForExist();
        await browser.keys("Enter");
      } else {
        await longRightClickEntry(browser, "left", name);
        await browser.$(showOnMap).waitForDisplayed();
        await browser.$(showOnMap).click();
      }
      await waitFor(() => browser.execute(name => {
        const pin = document.querySelector('.geo-pin[data-current="true"]');
        const map = document.querySelector(".geo-base");
        return pin && map.dataset.zoom === "20"
          && Math.abs(parseFloat(pin.style.left) - map.clientWidth / 2) < 1
          && Math.abs(parseFloat(pin.style.top) - map.clientHeight / 2) < 1
          && pin.querySelector(".geo-photo")?.title === name
          && document.querySelector(".geo-list .panel__card--cursor")?.dataset.entryName === name;
      }, name), { label: `Show on Map centers and focuses ${name}` });
      const menuTab = await browser.execute(() => document.querySelector(".geo-map").closest(".panel").dataset.panelId);
      await pressPanelKey(browser, menuTab, "w", { ctrl: true });
      await browser.$(".geo-map").waitForExist({ reverse: true });
      await waitFor(() => browser.execute(() => document.activeElement.closest(".panel")?.dataset.panelId === "left"),
        { label: "Show on Map restores the source panel on close" });
    }

    await pressWindowKey(browser, "p", { ctrl: true, shift: true });
    await browser.$('[data-modal-id="command-palette"] input').waitForExist();
    await browser.keys("geo grid".split(""));
    await browser.keys("Enter");
    await browser.$(".geo-map").waitForExist();
    const id = await browser.execute(() => document.querySelector(".geo-map").closest(".panel").dataset.panelId);
    await waitFor(() => browser.execute(() =>
      document.querySelector(".geo-badge")?.textContent === "3"
      && document.querySelector(".geo-map .disk-caption span")?.textContent === "In view 3 / 3"),
      { label: "Only three geotagged files, excluding the Null Island video" });
    await browser.$(".geo-photo .panel__thumb-img--loaded").waitForExist();
    if (online) {
      await waitFor(() => browser.execute(() => {
        const canvas = document.querySelector(".geo-base canvas");
        if (!canvas) return false;
        const pixels = canvas.getContext("2d").getImageData(0, 0, canvas.width, canvas.height).data;
        return new Set(pixels).size > 12;
      }), { label: "OpenFreeMap paints the sample location" });
    }
    await browser.saveScreenshot(path.join(artifactsDir, "screenshots", "geo-grid.png"));
    // Let the slideshow advance away from the initial cursor before drilling.
    await browser.$(".geo-map .disk-caption").moveTo();
    const play = browser.$('.geo-map [aria-label="Play slideshow"]');
    if (await play.isExisting()) await play.click();
    await browser.$('.geo-photo[title="b.jpg"] .panel__thumb-img--loaded').waitForExist({ timeout: 18000 });
    await browser.$('.geo-photo[title="b.jpg"]').click();
    await waitFor(() => browser.execute(() =>
      document.querySelectorAll(".geo-photo").length === 2
      && document.querySelector(".geo-badge")?.textContent === "2"
      && document.querySelector(".geo-list .panel__card--cursor")?.dataset.entryName === "b.jpg"
      && document.activeElement === document.querySelector(".geo-map").closest(".panel")),
    { label: "Clicking the second slide splits the group and focuses b.jpg" });
    const previousZoom = await browser.$(".geo-base").getAttribute("data-zoom");
    for (const [layout, name] of [["card", "nearby.mov"], ["row", "b.jpg"]]) {
      await browser.$(`.geo-list .panel__${layout}[data-entry-name="${name}"]`).click();
      await waitFor(() => browser.execute((layout, name) => {
        const pin = document.querySelector('.geo-pin[data-current="true"]');
        const map = document.querySelector(".geo-base");
        return document.querySelector(`.geo-list .panel__${layout}--cursor`)?.dataset.entryName === name
          && Number(map.dataset.zoom) === 20
          && pin && Math.abs(parseFloat(pin.style.left) - map.clientWidth / 2) < 1
          && Math.abs(parseFloat(pin.style.top) - map.clientHeight / 2) < 1
          && document.querySelector(".geo-map .disk-caption span").textContent !== "In view 3 / 3";
      }, layout, name), { label: `Clicking a ${layout} centers ${name} at maximum zoom` });
      await pressPanelKey(browser, id, "Escape");
      await waitFor(() => browser.execute(zoom =>
        document.querySelector(".geo-map .disk-caption span")?.textContent === "In view 3 / 3"
        && Math.abs(Number(document.querySelector(".geo-base").dataset.zoom) - Number(zoom)) < 0.001, previousZoom),
      { label: "Escape restores the previous viewport" });
      await pressPanelKey(browser, id, "g");
    }
    await browser.$(".geo-badge").click();
    await waitFor(() => browser.execute(() => document.querySelector(".geo-map .disk-caption")?.textContent.includes("At pin")),
      { label: "Same-coordinate cluster is isolated" });
    await browser.$(".geo-list .panel__card--cursor").waitForExist();
    await pressPanelKey(browser, id, "Escape");
    await pressPanelKey(browser, id, "g");
    await browser.$(".geo-list .panel__row--cursor .panel__col-icon").waitForExist();
    await browser.$(".geo-list .panel__row .panel__thumb").waitForExist({ reverse: true });
    await waitFor(() => browser.execute(() => {
      const buttons = [...document.querySelectorAll(".geo-map .disk-caption button")];
      return buttons.length === 4 && buttons.every(b => b.title && b.getAttribute("aria-label")
        && b.querySelector("svg") && !b.textContent.trim());
    }), { label: "Four labeled icon buttons including a single layout toggle" });
    await browser.saveScreenshot(path.join(artifactsDir, "screenshots", "geo-rows.png"));
    await browser.$('.geo-list .panel__row--cursor[data-entry-name="b.jpg"]').waitForExist();
    await browser.$('[data-testid="geo-layout-toggle"][aria-label="Switch to thumbnail grid"]').click();
    await browser.$('.geo-list .panel__card--cursor[data-entry-name="b.jpg"]').waitForExist();

    await browser.$('[data-testid="geo-layout-toggle"][aria-label="Switch to compact rows"]').waitForExist();
    await browser.$(".geo-list .panel__card--cursor .panel__thumb").waitForExist();
    await browser.$(`.geo-list [data-entry-name="${longName}"]`).click();
    await waitFor(() => browser.execute(() => {
      const card = document.querySelector(".geo-list .panel__card--tooltip");
      if (!card) return false;
      const box = card.getBoundingClientRect();
      const thumb = card.querySelector(".panel__thumb").getBoundingClientRect();
      const name = card.querySelector(".panel__card-name");
      const text = name.getBoundingClientRect();
      return thumb.right <= text.left && thumb.height >= 40
        && text.top >= box.top && text.bottom <= box.bottom
        && name.scrollHeight <= name.clientHeight + 1
        && !card.querySelector(".panel__card-meta").getClientRects().length;
    }), { label: "Expanded Geo Grid card shows the full filename beside the thumbnail" });
    await browser.saveScreenshot(path.join(artifactsDir, "screenshots", "geo-expanded.png"));
    await pressPanelKey(browser, id, "f");
    await browser.keys("b.jpg".split(""));
    await browser.$('.geo-photo[title="b.jpg"]').waitForExist();
    await browser.$(".geo-badge").waitForExist({ reverse: true });
    await browser.keys("Escape");
    await browser.$(".geo-badge").waitForExist();
    await pressPanelKey(browser, id, "w", { ctrl: true });
    await browser.$(".geo-map").waitForExist({ reverse: true });
    await waitFor(() => browser.execute(() => document.activeElement.closest(".panel")?.dataset.panelId === "left"),
      { label: "Geo Grid restores the listing" });
  } finally { style(old); }
}
