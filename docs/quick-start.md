# Quick start

English | [日本語](quick-start.ja.md) | [中文](quick-start.zh-CN.md) · [Back to README](../README.md)

From installing to using Tachyon's models in Claude Code, Codex or OpenCode: six steps, about 5 minutes. Use any of the three clients, or all of them; the steps below show each of them. The screenshots are the dark interface on Windows 11; the app follows the system's light or dark setting, and what differs on macOS is described in words.

If you only want to search the company's Confluence, Jira, Teams and so on, without Tachyon's models, there is a smaller app: see the [quick start of Knowledge MCP](quick-start-mcp.md).

## 1. Install

Download the installer from the newest version folder in the repository's `releases/` directory (Windows: `tachyon-to-api_<version>_x64-setup.exe`; macOS: `tachyon-to-api_<version>_universal.dmg`) and run it.

The installer is not signed with a certificate the system trusts, so the first time you run it Windows shows "Windows protected your PC". Click **More info**:

Then click **Run anyway**.

Click **Next** through the setup wizard. It installs for the current user only and needs no administrator rights.

On the last page leave **Run Tachyon to API** ticked and click **Finish**: the app starts.

- **macOS**: open the dmg and drag the app into Applications. When macOS says it cannot verify the developer, open **System Settings → Privacy & Security** and click **Open Anyway**.
- You can also install by pasting one command instead of running the installer (the warnings above do not appear): see Install with one command.

## 2. Log in to Tachyon

The first time it starts, the app opens the Tachyon login window. Log in there once with your company account (company SSO: click **Continue with Microsoft**, or enter your email address and password). If you close the window without logging in, the app stops asking; log in later with **Log in** on the **Status** page.

When the login succeeds the window closes, and the **Tachyon login** card on the **Status** page of the main window shows your name and **Logged in**. The login is kept in the app's own browser profile, so you do not log in again; when it expires, the app refreshes it in the background.

## 3. Turn on a routing switch

The **Routing** card on the **Status** page has a switch each for Claude Code, Codex and OpenCode. Turn on the ones you want to use.

With a switch on, the line from that client to the proxy and on to Tachyon lights up in the route map, and the state at the top right of the window turns to a green **Running**.

**When Claude Code, Codex or OpenCode is not installed on the computer yet**, there is an **Install** button in place of its switch. Click it: the app downloads and installs the client, then turns its switch on and starts it (see [Installing and uninstalling](clients.md#installing-and-uninstalling-claude-code-codex-and-opencode)).

## 4. Open a new session

**Open a new session** after turning the switch on. If Claude Code sessions are running at that moment, the app first waits for them to close (they would be switched to Tachyon in the middle of their conversation): the Claude Code row says so, and **Switch now** skips the wait.

**Claude Code**: open a new terminal window and run `claude`.

**Codex**: run `codex` in a new terminal window, or start the desktop app or your editor again. It needs no OpenAI account; if Codex is logged in, see [Codex](clients.md#codex).

**OpenCode**: open OpenCode (the desktop app from the Start menu; the command-line version by running `opencode` in a terminal). **Tachyon / …** under the input box is the current model.

## 5. Choose a model

You do not have to: the default is the model chosen on the **Default model** card of the status page (see [Default model](clients.md#default-model)).

**Claude Code**: type `/model`. The list shows Tachyon's chat models, with the price and whether images are supported in the description. (If Claude Code is logged in, its own models stay in the list and Tachyon's are added: see [When Claude Code has its own login](clients.md#when-claude-code-has-its-own-login).) Choose with the up and down keys; the left and right keys change the effort.

**Codex**: type `/model` in the command line. In the desktop app, click the model name under the input box, then the model name in the box that opens (see [Choosing a model in Codex](clients.md#choosing-a-model-in-codex)).

**OpenCode**: click the model name under the input box to open the model list and type `Tachyon` in the search box: the models the app provides have **(Tachyon)** after their names. OpenCode's own models in the list do not go through this app.

## 6. Start asking

Use it as you always do. The model can read files, look at pictures and search the web (see [Files, the web and the reply language](files-and-web.md)).

**Claude Code**:

**Codex** (command line, and desktop app):

**OpenCode**:

Every request appears on the app's **Requests** page: which client sent it, which model it used and how long it took.

## What next

- **Let the model search the company's Confluence, Jira, Bitbucket, Backlog, SharePoint and file server**: click a system on the **Connections** page (in the **Company knowledge MCP** group of the navigation) to connect it. See [Company knowledge search](knowledge-search.md#connecting).

- **The app keeps running in the tray after you close the main window.** The icon is at the bottom-right of the taskbar, next to the clock (macOS: the menu bar). To stop it, choose **Quit** in the tray menu: the Claude Code, Codex and OpenCode settings are restored. See [The tray icon](using-the-app.md#the-tray-icon).

- **When something goes wrong**: start with the [common questions](faq.md).
