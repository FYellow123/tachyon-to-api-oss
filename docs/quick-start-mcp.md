# Knowledge MCP: quick start

English | [日本語](quick-start-mcp.ja.md) | [中文](quick-start-mcp.zh-CN.md) · [Back to README](../README.md)

From installing to letting Claude Code, Codex, OpenCode or Kiro search the company's content: four steps, about 5 minutes. The screenshots are the dark interface on Windows 11; the app follows the system's light or dark setting, and what differs on macOS is described in words.

If you use Tachyon to API already, or want Tachyon's models as well, you do not need this app: Tachyon to API includes the search (see [its quick start](quick-start.md)).

## 1. Install

Download it from the newest version folder in the repository's `releases/` directory, and run it:

- **Windows**: `knowledge-mcp_<version>_x64-setup.exe`. It installs for the current user only, without administrator rights.
- **macOS**: `tachyon-to-api_<version>_universal.dmg`. It has both apps: drag **Knowledge MCP** into the Applications folder.

The installer is not signed with a certificate the system trusts, so your system warns you the first time. When Windows shows "Windows protected your PC", click **More info** → **Run anyway**; on macOS, open **System Settings → Privacy & Security** and click **Open Anyway**.

Click **Next** through the setup wizard and **Finish** on its last page: the app starts. You can also install by pasting one command (the warning above does not appear): see Install with one command.

## 2. Connect the company's systems

When you open the app for the first time, the **Connections** page has nothing connected. Click the box of each system you use, or **Connect all**, and log in with your company account in the window that opens. Systems you are already logged in to are skipped.

The box of a connected system lights up and shows your name. After the first connection the **MCP** switch at the top right goes on by itself, and the app registers the search in the Claude Code, Codex, OpenCode and Kiro installed on your computer.

- **fileserver** (the file server) needs no connection: the app reads it with the account you log in to the computer with. It can only be reached inside the company network.
- **Teams** is not searched at first. Click its box to switch it on, and choose which chats to leave out: read [Teams messages](knowledge-search.md#teams-messages) before you do.

## 3. Start a new session and ask

The search only takes effect in **newly opened** sessions: run `claude` or `codex` again, or reopen OpenCode or Kiro. Then ask as usual. The model decides whether to search and what for, for example:

- "Are there Jira issues like the X20 timeout problem?"
- "Read this Confluence page and sum it up in three points: <link>"
- "Is there an interface specification for the X20 on the file server?"

The model gets to see exactly what you have the rights to see.

## 4. See what the model looked up

Every search and read of the model is listed under **Calls**, below the connections: the query, the systems it reached and how long it took. Click a row for the details.

## What next

- **Closing the main window keeps the app running in the tray, and the search works only while the app runs.** The icon is next to the clock at the bottom-right of the taskbar (macOS: in the menu bar). To stop the app, choose **Quit** in the tray menu.
- **What can be found in each system, the file server and Teams in detail**: see [Company knowledge search](knowledge-search.md).
- **The tray, the settings, and using it together with Tachyon to API**: see [Knowledge MCP](knowledge-mcp.md).
- **If something goes wrong**: start with [Common questions](faq.md).
