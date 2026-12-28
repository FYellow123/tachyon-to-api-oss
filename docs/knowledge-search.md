# Company knowledge search (Confluence, Jira, Bitbucket, Backlog, SharePoint, file server, Teams)

English | [日本語](knowledge-search.ja.md) | [中文](knowledge-search.zh-CN.md) · [Back to README](../README.md)

The app runs an MCP server on the proxy port (`http://127.0.0.1:8787/mcp`). With it, the models in Claude Code, Codex, OpenCode and Kiro can search and read the company's systems with your own permissions:

- **Confluence**: pages, blog posts, comments, and the text of attached Office files and PDFs; a page also shows its labels and child pages
- **Jira**: issues with all their fields (custom fields too), comments, the change history, and the Bitbucket commits, branches and pull requests linked to the issue
- **Bitbucket**: the code on each repository's default branch (searched), and for reading also other branches and tags, the commit history, single commits, pull requests (one, or a repository's list), what one branch has that another has not, and the lists of projects and repositories
- **Backlog**: issues and comments, wikis, documents and shared files; issues can also be narrowed down by project, status and assignee (for example, the issues assigned to you that are not done)
- **SharePoint** (and OneDrive): the files on its sites, found by name and by the text inside Office files and PDFs, the sites' pages and list items, and the files of Teams channels; a folder or library lists what is in it, a site its libraries
- **File server** (`\\fileserver`): the folders and files in the shared folders, found by name; Office files, PDFs and text files can be read
- **Teams** (off until you switch it on): what was written in chats, channels and meetings, as far as the Teams app on your computer keeps it, without what looks personal

The model decides whether to search, what to search for and which results to read in full. When it meets a name, abbreviation or term it cannot understand from general knowledge, the app asks it to search the company knowledge first, before it answers or asks you. What it finds stays in the client's session history, so follow-up questions do not need a new search. This works independently of routing: it also works while the client talks to Anthropic directly (as long as the app is running).

**Both apps have this search**, and it works the same in both: in Tachyon to API it is the **Company knowledge MCP** group of the navigation, and in Knowledge MCP it is the whole app. "The app" on this page means the one you use.

## Connecting

On the **Connections** page (in the **Company knowledge MCP** group of the navigation), click the box of a system that is not connected (with two or more not connected, **Connect all** is also there). A login window opens and you log in to each system in turn (systems you are already logged in to are skipped). With that login the app creates a token that **never expires** and saves it in `config.toml` (as plain text; SharePoint gets no token, see the table):

| System | What the app creates |
|---|---|
| Confluence, Jira | A personal access token |
| Bitbucket | An HTTP access token with project admin and repository admin permissions |
| Backlog | An API key with the memo `Tachyon to API (<computer name>)` |
| SharePoint | No token: the app searches with the login itself, which it keeps in memory only and renews in the background when it expires |

When you connect again, the app revokes the token or key it created last time. The login window can save your password: it asks the first time you log in, and afterwards you can click an input box and pick the saved account (Windows only, and the same goes for the Tachyon login window). The login stays in the app's browser profile, so the next connection usually does not ask for the password again.

If a system cannot be connected (it cannot be reached, it answers with errors, it does not tell the app that you are logged in, or it does not create a token that works), the login window closes by itself, usually within about 10 seconds (about 20 when the system does not answer at all, for example outside the company network), and the reason is shown on the **Connections** page. A connection you had before stays as it was. While you are still logging in, the window stays open for up to 5 minutes.

## The file server

The file server needs no connecting and has no token: the app reads it with the account you are logged in to your computer with, so the models see exactly the shared folders and files you can open yourself.

- **Windows**: every shared folder of `\\fileserver` that you can read is covered.
- **macOS**: connect to the shared folders in Finder first (**Go → Connect to Server**, `smb://fileserver`). Only the shared folders that are connected are covered; with none connected, the file server shows as not reachable.

**Searching is by name.** The server has no search of its own, so the app goes through the shared folders in the background and keeps an index of the folder and file names on your computer. A search then takes a second or two. The text inside the files is not searched; the model reads a file once it has found it by name.

- The first index takes several minutes (there are several million files); until it is done, searches cover what has been gone through so far.
- The index is made anew every 24 hours while the app is running. Files added in between are found after the next refresh; reading a folder always shows what is in it at that moment.
- The app only goes through the server while the MCP switch and the file server's own switch are on.

**Its box and line in the diagram.** In the diagram on the **Connections** page, the `fileserver` box, at the right end of the bottom row, is the file server's switch. It is lit while the models can search it (it is switched on, the server can be reached, and the MCP switch is on). Click it to stop searching the file server, and again to search it. Outside the company network the server cannot be reached and the box is not lit; the other systems are not affected. Hovering over the box shows why it is not lit, and a line below the diagram, under the box, shows how many files are indexed and when the index was last made. While the app is going through the server, the box itself fills up as the work goes on: a refresh shows the percentage in the box (measured against the size of the index before), and the first index, which has nothing to be measured against, runs stripes across the box and shows how many folders and files have been gone through so far. The line below gives the numbers in full.

## Teams messages

The Teams app keeps the messages it has shown on your computer. When you switch **Teams** on, the models can search and read those: the app reads the Teams app's files, sends nothing to Teams and needs no login. This works with the Teams app for Windows and for macOS. The files of Teams channels are found through SharePoint, whether this is on or not.

It is **off** until you click the **Teams** box in the diagram on the **Connections** page, because these are people's conversations. Consider this before you switch it on: like everything else the search finds, the messages go to the service your tool uses. That is Tachyon while the tool is routed, and Anthropic or another provider while it is not.

**On a Mac, allow it once.** macOS 27 keeps apps away from each other's data. After you switch **Teams** on, macOS reports that it blocked the app, and the box says **Not allowed**. Click the box: System Settings opens at **Privacy & Security → Files & Folders**. Find the app there (**Tachyon to API** or **Knowledge MCP**; each needs it once) and switch on **Microsoft Teams**. The app notices this within a few seconds and reads the chats. If more than ten minutes have passed, click the box again.

**What the models do not get to see**

- **Chats you leave out.** All chats, channels and meetings are searched at first. **choose chats** under the diagram opens the list: one-to-one chats, group chats, meetings and channels (by team), each of which opens to the single chats. Uncheck what should never be searched. Unchecking a whole group, such as **One-to-one chats** or a team, also leaves out the chats that come later; single chats in it can be checked again.
- **Personal messages.** The app goes through the messages on your computer and leaves out what looks personal: health, family, days off, salary, going out and the like. In one-to-one chats it only shows messages with a sign that they are about work. Elsewhere, when work and personal matters are in one message, only the personal lines are taken out. Organizing company events, such as the year-end party, counts as work.
- **Passwords, keys, mail addresses and phone numbers.** They are blanked.
- **Deleted messages**, your notes to yourself and call lists.

A search says how many matching messages were left out as personal. Names of people are shown as they are.

> This works with lists of words. It leaves out some messages about work, and it **can miss personal ones**. If a chat must never be seen by a model, leave the chat out.

**What can be found.** One-to-one and group chats are usually complete. Of channels, the Teams app keeps only what it has loaded, so a message missing here can still be in Teams. The query can be narrowed down with `from:`, `in:`, `after:` and `before:`, for example `timeout in:"X20" after:2026-12-01`. The app reads the messages into its memory in the background, when it starts and when you switch Teams on, and again when a search needs them; it lets them go 15 minutes after the last search and keeps only the list of the chats; the app writes them nowhere, except into the debug files while debug mode or the trace log is on.

## The MCP switch

The switch at the right of the card's title registers the MCP server with the installed Claude Code, Codex, OpenCode and Kiro (IDE or CLI; and with any of them installed later). Each of the four also has a switch of its own, its box at the top of the diagram: click a box to take the search out of that tool only, and again to put it back. While the MCP switch is off the boxes are faint and keep their setting; a tool that is not installed has a dashed box that cannot be clicked. The registration **stays after you quit the app**; switching it off removes it. It is switched on automatically after the first successful connection. It applies only to **new** sessions.

- Claude Code: `mcpServers.tachyon-to-api` in `~/.claude.json` (in the `CLAUDE_CONFIG_DIR` folder if that is set), plus `mcp__tachyon-to-api` in `permissions.allow` of `~/.claude/settings.json` (the tools only read, so calls do not ask for permission), and next to it a `Read(…)` rule for the folder where `read` saves the files it hands over (without it Claude Code asks before it reads a file outside the project)
- Codex: `mcp_servers.tachyon-to-api` in `~/.codex/config.toml` (its tools run without asking, with the timeout raised to 150 seconds)
- OpenCode: `mcp.servers.tachyon-to-api` in the global config (with the timeout raised to 150 seconds)
- Kiro (the IDE and the CLI share the file): `mcpServers.tachyon-to-api` in `~/.kiro/settings/mcp.json`, with `"autoApprove": ["*"]` (calls do not ask for permission). If you turn the server off or limit its tools in Kiro, the app keeps your choice

## When a token stops working

A token can expire or be revoked, and the SharePoint login can expire. The app checks the connections at startup, every 30 minutes, when a search or read fails and when the main window comes to the front (for a system that cannot be reached, see [Behind a company proxy](company-proxy.md#company-knowledge-search)). Once a token or the SharePoint login is found not to work, its box on the **Connections** page turns red (**Token invalid**; SharePoint: **Login expired**); if the MCP switch is on, the app also shows a notification and the tray dot turns yellow until you reconnect.

## The tools

| Tool | What it does |
|---|---|
| `search` | Searches all systems at once, or only some of them: the text in Confluence, Jira and Backlog, the code in Bitbucket, files, pages and list items in SharePoint, folder and file names on the file server, and Teams messages. Backlog issues can be narrowed down with `project:`, `status:` and `assignee:` in the query |
| `read` | Reads one result in full (a page, issue, wiki, document, attachment, code file, a file, page or list item on SharePoint or OneDrive, or a file or folder on the file server), with Word, Excel, PowerPoint and PDF turned into text, a draw.io diagram into the text of its shapes and their connections, and a zip file into the list of what is in it (each file in it can then be read). A file with no text to give (a picture, a scanned PDF, any other format) is handed over as it is: saved on your computer, with its path told to the model, whose own tools then open it; Claude Code, Codex and OpenCode are given a picture directly as well. The model can ask for any file this way instead of its text, for example to compute on a workbook or to look at the pages of a PDF. Links work too, including Confluence's short `/x/…` links and SharePoint sharing links. In Bitbucket it also reads files on any branch or tag, a repository's branches, tags, commits and pull requests, a commit or pull request with its diff, and what one branch has that another has not |

Every call of these tools is listed under **Calls** (on the same page, below the connections), with what the model asked for and which systems it reached. Click a row for the details; the list goes back 7 days.

On the settings page, the **Confluence · Jira · Bitbucket · Backlog · SharePoint** card lets you view, paste and clear the tokens (clearing and saving disconnects; the token on the server is not revoked). SharePoint has no token: **Disconnect** and saving disconnects it. The addresses are under **Advanced** (defaults: `https://atlassian.example.com/wiki`, `/jira` and `/bitbucket`, `https://example.backlog.com`, and `https://contoso.sharepoint.com`).

## Good to know

- These tokens can do all or almost all of what you can (Confluence and Jira tokens cannot be limited, and the Bitbucket token the app creates has admin permissions), and they are saved as plain text in the settings file on your computer.
- The Backlog API key is created through the Backlog web pages' own internal interface (Backlog's API does not accept a login session). If Backlog changes its pages, connecting automatically may stop working. Then create a key yourself under **Personal settings → API** in Backlog and paste it on the settings page.
- The file server's index holds the names of all the folders and files you can read, not their contents. It is kept unencrypted in the app's data folder (`smb-index`), like the settings. The index of a shared folder you can no longer read is deleted at the next refresh.
- Files on the file server larger than 50 MB are not read. The server's name can be changed in `config.toml` (`[knowledge.smb] server`); there is no setting for it in the window.
- The files `read` hands over are copies, saved unencrypted in the `originals` folder of the app's data (on Windows: `%LOCALAPPDATA%\io.github.fyellow123.tachyon-to-api\originals`). Each one is deleted a day after it was saved, and all of them when the app starts or quits. What is changed in a copy does not reach the original.
- Scanned PDFs and pictures are not turned into text (there is no OCR): they are handed over as files, and what the model makes of them is up to the tool and the model. Bitbucket is searched on the default branch only (other branches, commits and pull requests can be read but not searched). Backlog has no interface for searching code (code in its Git repositories cannot be searched); shared files are matched by name only, and at most 150 folders per project are looked at. OneNote notebooks in SharePoint cannot be read.
- The Teams app has no official way to read its files. An update of Teams can change them, and the search then finds nothing in Teams until the app is updated.
