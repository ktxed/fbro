import assert from "node:assert/strict";
import { clickSource, pressWindowKey } from "../browser.mjs";
import { cssString, waitFor } from "../wait.mjs";
import { sourceBarGeometry } from "./panel-resize.mjs";

const MENU = '[data-testid="source-context-menu"]';

function volumeSelector(panelId, sourceId) {
  return `[data-testid="panel-${panelId}"] [data-source-id="${cssString(sourceId)}"]`;
}

async function openMenuByRightClick(browser, panelId, sourceId) {
  await browser.execute(({ selector }) => {
    const host = document.querySelector(selector);
    const button = host?.matches("button") ? host : host?.querySelector("button");
    if (!button) throw new Error(`no volume button for ${selector}`);
    const rect = button.getBoundingClientRect();
    button.dispatchEvent(new MouseEvent("contextmenu", {
      bubbles: true, cancelable: true, button: 2,
      clientX: rect.left + 4, clientY: rect.top + 4,
    }));
  }, { selector: volumeSelector(panelId, sourceId) });
  const menu = await browser.$(MENU);
  await menu.waitForDisplayed({ timeout: 10_000, timeoutMsg: "remote source context menu did not open" });
  return menu;
}

async function expectMenuClosed(browser, label) {
  await waitFor(async () => !(await browser.$(MENU).isExisting()), { timeout: 10_000, label });
}

async function activeIsVolumeOrListing(browser, panelId, sourceId) {
  return browser.execute(({ panel, source }) => {
    const active = document.activeElement;
    return !!active && (active.closest(`[data-source-id="${source}"]`) !== null
      || active.closest(`[data-testid="panel-${panel}"]`) !== null);
  }, { panel: panelId, source: cssString(sourceId) });
}

/**
 * Remote source menu on the connecting peer (B): items, Escape, keyboard
 * opening, Sharing settings…, Force reconnect, and Disconnect (all of the
 * peer's sources). "Remove source" is covered by Rust unit tests only, because
 * this flow shares a single source and needs it again afterwards.
 */
export async function runRemoteSourceMenu(browser, observer, panelId, source) {
  await clickSource(browser, panelId, source.id);
  await waitFor(() => observer.state.panels[panelId]?.sourceId === source.id,
    { timeout: 10_000, label: "remote source active before opening its menu" });

  const panel = `[data-testid="panel-${panelId}"]`;
  await browser.$(panel + ' [data-testid="panel-show-hidden"]').waitForEnabled();
  assert.equal(await browser.$(panel + ' [data-testid="panel-folder-sizes"]').isEnabled(), false);

  // Docker hostnames can be short. Constrain only the collapsed label so
  // the real overflow detector and expand/collapse buttons are exercised.
  const remote = volumeSelector(panelId, source.id);
  await browser.execute(selector => {
    const style = document.createElement("style");
    style.id = "smoke-remote-label";
    style.textContent = selector + ":not(.panel__remote-volume--expanded) { max-width: 12ch; }";
    document.head.append(style);
  }, remote);
  try {
    const toggle = await browser.$(remote + " .panel__remote-volume-toggle");
    await toggle.waitForExist();
    const before = await sourceBarGeometry(browser, panelId);
    await toggle.click();
    await browser.$(remote + ".panel__remote-volume--expanded").waitForExist();
    const expanded = await sourceBarGeometry(browser, panelId);
    assert.deepEqual(expanded.group, before.group);
    assert.equal(expanded.height, before.height);
    await toggle.click();
  } finally {
    await browser.execute(() => document.getElementById("smoke-remote-label")?.remove());
  }

  // Right-click shows the four remote actions; Escape closes and returns focus.
  await openMenuByRightClick(browser, panelId, source.id);
  for (const action of ["force-reconnect", "sharing-settings", "disconnect-peer", "remove-source"]) {
    if (!(await browser.$(`[data-testid="source-${action}"]`).isExisting())) {
      throw new Error(`remote source menu is missing ${action}`);
    }
  }
  await browser.keys("Escape");
  await expectMenuClosed(browser, "Escape closes the remote source menu");
  await waitFor(() => activeIsVolumeOrListing(browser, panelId, source.id),
    { timeout: 10_000, label: "focus returns to the panel after closing the source menu" });

  // The registry command opens the same menu from the keyboard.
  await pressWindowKey(browser, "E", { ctrl: true, shift: true });
  await (await browser.$(MENU)).waitForDisplayed({ timeout: 10_000, timeoutMsg: "app.source_menu did not open the menu" });
  await browser.keys("Escape");
  await expectMenuClosed(browser, "Escape closes the keyboard-opened source menu");

  // Sharing settings… opens Settings on the Sharing tab.
  await openMenuByRightClick(browser, panelId, source.id);
  await (await browser.$('[data-testid="source-sharing-settings"]')).click();
  await expectMenuClosed(browser, "Sharing settings… closes the source menu");
  const settings = await browser.$('[data-modal-id="settings"]');
  await settings.waitForDisplayed({ timeout: 10_000 });
  const tab = await browser.$('[data-testid="settings-tab-sharing"]');
  if ((await tab.getAttribute("aria-selected")) !== "true") {
    throw new Error("Sharing settings… did not select the Sharing tab");
  }

  // An unused unreachable peer disappears early (30 s), one being copied from
  // waits longer (5 min). A short copying wait warns about long copies.
  const retireIdle = await browser.$('[data-testid="remote-retire-idle"]');
  const retireBusy = await browser.$('[data-testid="remote-retire-busy"]');
  await retireIdle.waitForDisplayed({ timeout: 10_000, timeoutMsg: "Sharing tab has no remove-after control" });
  const general = () => observer.state.settings.general;
  if (general().remoteRetireIdleSeconds !== 30 || general().remoteRetireBusySeconds !== 300) {
    throw new Error("remove-after should default to 30 s idle and 300 s while copying");
  }
  if (await browser.$('[data-testid="remote-retire-warning"]').isExisting()) {
    throw new Error("the default waits must not show the long-copy warning");
  }
  await retireBusy.selectByAttribute("value", "60");
  await waitFor(() => general().remoteRetireBusySeconds === 60, { timeout: 10_000, label: "copying wait set to 1 minute" });
  await (await browser.$('[data-testid="remote-retire-warning"]')).waitForDisplayed({
    timeout: 10_000, timeoutMsg: "a short copying wait shows no long-copy warning",
  });
  await retireBusy.selectByAttribute("value", "300");
  await waitFor(() => general().remoteRetireBusySeconds === 300, { timeout: 10_000, label: "copying wait restored" });
  await waitFor(async () => !(await browser.$('[data-testid="remote-retire-warning"]').isExisting()),
    { timeout: 10_000, label: "the long-copy warning disappears at 5 minutes" });
  await browser.keys("Escape");
  await waitFor(async () => !(await settings.isDisplayed()), { timeout: 10_000, label: "Settings closed" });

  // The Jobs dialog's Sources tab lists the source with its health.
  await pressWindowKey(browser, "j");
  const jobs = await browser.$('[data-modal-id="jobs"]');
  await jobs.waitForDisplayed({ timeout: 10_000, timeoutMsg: "J did not open the Jobs dialog" });
  await (await browser.$('[data-testid="jobs-tab-sources"]')).click();
  const healthRow = `[data-testid="source-health-row"][data-source-id="${cssString(source.id)}"]`;
  await (await browser.$(healthRow)).waitForDisplayed({ timeout: 10_000, timeoutMsg: "Sources tab has no row for the remote source" });
  await waitFor(async () => (await browser.$(healthRow).getAttribute("data-health")) === "connected",
    { timeout: 10_000, label: "Sources tab reports the mounted remote source as connected" });
  if (!(await browser.$(`${healthRow} [data-testid="source-reconnect"]`).isExisting())) {
    throw new Error("Sources tab row has no Reconnect now button");
  }
  // The Peers tab reports the paired peer we have mounted as connected.
  await (await browser.$('[data-testid="jobs-tab-peers"]')).click();
  await waitFor(async () => (await browser.$('[data-testid="peer-row"][data-peer-state="connected"]').isExisting()),
    { timeout: 10_000, label: "Peers tab shows the mounted peer as connected" });
  await browser.keys("Escape");
  await waitFor(async () => !(await jobs.isDisplayed()), { timeout: 10_000, label: "Jobs dialog closed" });

  // Force reconnect keeps the source and brings it back to a usable state.
  await openMenuByRightClick(browser, panelId, source.id);
  await (await browser.$('[data-testid="source-force-reconnect"]')).click();
  await expectMenuClosed(browser, "Force reconnect closes the source menu");
  await waitFor(() => {
    const status = observer.state.remoteSourceStatus?.[source.id];
    return observer.state.sources[source.id] && (!status || status.status === "connected");
  }, { timeout: 30_000, label: "remote source usable after force reconnect" });

  // Disconnect drops the source (and the rest of the peer's sources). While the
  // frontend sees an active job, the first activation only arms the
  // confirmation and keeps the menu open; the second one sends the intent.
  // The sources patch goes only to the connection that sent the intent (here the
  // browser), so assert on the page, not on the observer's separate connection.
  await openMenuByRightClick(browser, panelId, source.id);
  await (await browser.$('[data-testid="source-disconnect-peer"]')).click();
  const sourceOnPage = () => browser.execute((selector) => document.querySelector(selector) !== null,
    volumeSelector(panelId, source.id));
  try {
    await waitFor(async () => !(await sourceOnPage()), { timeout: 2_000, label: "Disconnect removes the remote source" });
  } catch {
    const armed = await browser.$('[data-testid="source-disconnect-peer"].context-menu__item--armed');
    if (await armed.isExisting()) await armed.click();
  }
  await waitFor(async () => !(await sourceOnPage()),
    { timeout: 10_000, label: "Disconnect from the source menu removes the remote source from the source bar" });
  await expectMenuClosed(browser, "source menu closed after Disconnect");

  // Resync the observer: repeating the (idempotent) disconnect answers it with a
  // fresh sources patch, which the browser's own request cannot do.
  observer.sendIntent("DisconnectRemotePeer", undefined, { sourceId: source.id });
  await waitFor(() => !observer.state.sources[source.id],
    { timeout: 10_000, label: "observer sees the remote source gone after Disconnect" });
}
