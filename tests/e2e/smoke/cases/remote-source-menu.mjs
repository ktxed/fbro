import { clickSource, pressWindowKey } from "../browser.mjs";
import { cssString, waitFor } from "../wait.mjs";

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
  await browser.keys("Escape");
  await waitFor(async () => !(await settings.isDisplayed()), { timeout: 10_000, label: "Settings closed" });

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
