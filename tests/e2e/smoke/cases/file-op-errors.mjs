import fs from "node:fs";
import path from "node:path";
import { backendPath, hostPath } from "../config.mjs";
import { clickEntry, closeTerminalJobDialog, confirmOperation, expectPanelListingFocus, goToPanelPath } from "../browser.mjs";
import { waitFor } from "../wait.mjs";
import { expectModalFocus } from "./modal-focus.mjs";

const fileJobSelector = '[data-testid="job-chip"][data-job-kind="file-op"]';

async function checkPausedCopy(browser, observer, fixture, aDst) {
  const name = "paused-copy.txt";
  const destination = path.posix.join(aDst, `paused-copy-${Date.now()}`);
  fs.writeFileSync(path.join(hostPath(fixture), name), "paused payload\n");
  fs.mkdirSync(hostPath(destination));
  await goToPanelPath(browser, observer, "left", fixture);
  await goToPanelPath(browser, observer, "right", destination);
  await observer.waitForEntry("left", name, "file");
  await clickEntry(browser, "left", name);
  await browser.keys("F5");
  const paused = await browser.$('[data-testid="file-operation-start-paused"]');
  await paused.waitForDisplayed({ timeout: 10_000 });
  if (!(await paused.isSelected())) await paused.click();
  await confirmOperation(browser, "file.copy.background");

  const chip = await browser.$(fileJobSelector);
  await chip.waitForDisplayed({ timeout: 10_000 });
  const jobId = await chip.getAttribute("data-job-id");
  const selector = `${fileJobSelector}[data-job-id="${jobId}"]`;
  let result;
  try {
    const progress = await chip.$('[data-testid="job-progress"][role="progressbar"]');
    await progress.waitForExist({ timeout: 10_000 });
    if (await progress.getAttribute("aria-valuenow") !== "0") {
      throw new Error("A paused copy should report 0% before transferring any bytes");
    }
    const fill = await browser.execute(el =>
      getComputedStyle(el).getPropertyValue("--job-progress").trim(), chip);
    if (fill !== "0%") throw new Error(`Paused copy fill disagrees with progress: ${fill}`);

    await goToPanelPath(browser, observer, "left", path.posix.dirname(fixture));
    await goToPanelPath(browser, observer, "right", aDst);
    // WebKit's getText() skips the ellipsized label and returns only "Paused0%".
    const open = await chip.$('[data-testid="job-open"]');
    const { label, title, text } = await browser.execute(button => ({
      label: button.querySelector(".jobs-bar__job-label")?.textContent,
      title: button.title,
      text: button.textContent,
    }), open);
    if (label !== `Copying ${name} to ${destination}` || title !== label || !text.includes("Paused")) {
      throw new Error(`Unexpected paused copy after navigation: ${JSON.stringify({ label, title, text })}`);
    }
    const resume = await chip.$('button[data-testid="job-pause-toggle"][aria-label="Resume job"]');
    await resume.waitForDisplayed({ timeout: 10_000 });
    await browser.execute(button => {
      button.focus();
      const send = WebSocket.prototype.send;
      const resumes = [];
      WebSocket.prototype.send = function(data) {
        if (typeof data === "string") {
          const message = JSON.parse(data);
          if (message.type === "Intent" && message.name === "ResumeJob") resumes.push(message.args?.jobId);
        }
        return send.call(this, data);
      };
      // A small copy can finish and close an accidentally opened dialog before WebDriver returns.
      let opened = false;
      const dialogs = new MutationObserver(() => {
        if (document.querySelector('[data-testid="job-dialog"]')) opened = true;
      });
      dialogs.observe(document.body, { childList: true, subtree: true });
      window.__stopResumeCheck = () => {
        dialogs.disconnect();
        WebSocket.prototype.send = send;
        delete window.__stopResumeCheck;
        return { resumes, opened };
      };
    }, resume);
    await browser.keys("Enter");
    await browser.$(selector).waitForExist({ reverse: true, timeout: 10_000 });
  } finally {
    result = await browser.execute(selector => {
      const cancel = document.querySelector(selector + " .jobs-bar__job-close");
      cancel?.click();
      return { cancelled: !!cancel, ...window.__stopResumeCheck?.() };
    }, selector);
    if (result.cancelled) await browser.$(selector).waitForExist({ reverse: true, timeout: 10_000 });
  }
  if (result.resumes.length !== 1 || result.resumes[0] !== jobId) {
    throw new Error(`Expected one ResumeJob for ${jobId}, got ${JSON.stringify(result.resumes)}`);
  }
  if (result.opened) throw new Error("Resuming from the jobs bar opened the job dialog");
  if (fs.readFileSync(path.join(hostPath(destination), name), "utf8") !== "paused payload\n") {
    throw new Error("Resumed copy did not deliver the expected file contents");
  }
  await expectPanelListingFocus(browser, "right", "completed job returns focus to the active listing");
}

export async function runFileOpErrorsFlow(browser, observer) {
  const aSrc = backendPath("a", "src");
  const aDst = backendPath("a", "dst");
  const fixture = path.posix.join(aSrc, "file-op-errors");
  const tree = path.posix.join(fixture, "tree");
  const brokenSource = path.posix.join(tree, "blocked.bin");
  const brokenHost = hostPath(brokenSource);
  const destinationTree = hostPath(path.posix.join(aDst, "tree"));

  fs.mkdirSync(hostPath(tree), { recursive: true });
  fs.writeFileSync(brokenHost, "blocked payload\n");
  // The backend runs as uid 1000 in the e2e container, so dropping all read
  // bits forces a real read failure without relying on platform ACLs.
  fs.chmodSync(brokenHost, 0o000);
  fs.writeFileSync(path.join(hostPath(tree), "good.txt"), "copied payload\n");
  fs.mkdirSync(hostPath(aDst), { recursive: true });
  if (fs.existsSync(destinationTree)) fs.rmSync(destinationTree, { recursive: true });

  await checkPausedCopy(browser, observer, fixture, aDst);
  await goToPanelPath(browser, observer, "left", fixture);
  await observer.waitForEntry("left", "tree", "directory");
  await clickEntry(browser, "left", "tree");
  const cursor = observer.state.panels.left.cursor;

  // Start the job from the GUI connection so job messages reach the app.
  await browser.keys("F5");
  await expectModalFocus(browser, '[data-command-id="file.copy.confirm"]', "copy start dialog focus");
  const errorPolicy = await browser.execute(() =>
    document.querySelector('[data-testid="file-error-policy"]')?.value);
  if (errorPolicy !== "ask") {
    throw new Error(`Expected "Action on error" to default to Ask, got ${errorPolicy}`);
  }
  await confirmOperation(browser, "file.copy.confirm");

  const chip = await browser.$(fileJobSelector);
  await chip.waitForDisplayed({ timeout: 20_000 });

  const retry = '[data-command-id="job.decision.retry"]';
  await browser.$(retry).waitForDisplayed({ timeout: 20_000 });
  await expectModalFocus(browser, retry, "error decision focuses Retry");
  await browser.keys("j");
  if (observer.state.panels.left.cursor !== cursor) {
    throw new Error("Panel keys reached the listing under the error dialog");
  }

  const notifications = new Set(observer.state.notifications.entries.map((entry) => entry.id));
  await browser.keys("s");
  await waitFor(() => browser.execute(() => {
    const items = document.querySelector('[data-testid="skipped-items"]');
    return !!items && items.textContent.includes("blocked.bin");
  }), { label: "terminal skipped list contains the failed file" });
  if (fs.existsSync(path.join(destinationTree, "blocked.bin"))) {
    throw new Error("Skipped copy left a destination file");
  }
  if (fs.readFileSync(path.join(destinationTree, "good.txt"), "utf8") !== "copied payload\n") {
    throw new Error("Skipping one file stopped the rest of the folder copy");
  }

  fs.chmodSync(brokenHost, 0o600);
  if (fs.readFileSync(brokenHost, "utf8") !== "blocked payload\n") {
    throw new Error("Skipped copy removed or damaged its source");
  }
  fs.chmodSync(brokenHost, 0o644);
  await waitFor(() => observer.state.notifications.entries
    .some((entry) => !notifications.has(entry.id) && entry.message === "Skipped copying blocked.bin"),
  { label: "explicit Skip publishes a per-item toast" });

  await closeTerminalJobDialog(browser);
  await waitFor(() => browser.execute(() =>
    document.activeElement?.getAttribute("data-testid") === "panel-left"),
  { label: "error dialog restores the originating panel focus" });
}
