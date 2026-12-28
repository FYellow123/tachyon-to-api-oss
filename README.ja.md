# Tachyon to API と Knowledge MCP（オープンソース版）

[English](README.md) | 日本語 | [中文](README.zh-CN.md)

このリポジトリには、Windows / macOS のトレイに常駐するアプリが 2 つ（Rust + Tauri 2、画面は React）と、両方が使うライブラリがあります：

| | 内容 | ソース | はじめに読むページ |
|---|---|---|---|
| **Tachyon to API** | Tachyon GenAI ワークスペースの Web チャットを Claude Code・Codex・OpenCode のモデルとして使えるようにします。社内ナレッジ検索も含まれます | [`apps/tachyon-to-api`](apps/tachyon-to-api) | [クイックスタート](docs/quick-start.ja.md) |
| **Knowledge MCP** | 社内ナレッジ検索だけのアプリ。Tachyon もルーティングも使いません | [`apps/knowledge-mcp`](apps/knowledge-mcp) | [クイックスタート](docs/quick-start-mcp.ja.md) |
| **ナレッジ検索ライブラリ** | 検索の本体。両方のアプリが読み込む DLL（macOS は dylib） | [`crates/knowledge`](crates/knowledge) | [下記](#ナレッジ検索ライブラリ) |

> **非公式です。** このプロジェクトは Tachyon の提供元が作成・承認・サポートしているものではありません。Tachyon の Web アプリと同じ Web API を使っており、この API はいつでも変わる可能性があります。所属組織のルールと Tachyon の利用規約が認める場合にだけ使ってください。

## Tachyon to API

Tachyon to API は、Tachyon GenAI ワークスペースの Web チャットを **Claude Code**・**Codex**・**OpenCode** のモデルとして使えるようにするアプリです。パソコン上で **Anthropic Messages API**（`/v1/messages`）と、Codex 用の Responses API を提供して、各リクエストをあなた自身のログインで Tachyon に渡します。スイッチ 1 つで Claude Code、Codex、OpenCode の接続先をこのアプリに切り替え、オフにすると設定を元に戻します。

```
Claude Code / Codex / OpenCode ──▶ Tachyon to API (127.0.0.1:8787) ──▶ Tachyon
```

できること：

- Claude Code と Codex の `/model`、OpenCode のモデル一覧に Tachyon のチャットモデルを表示（effort も指定可能）
- Claude Code と Codex は、それ自体にログインしていなくても使えます。ログイン済みの場合はログインと元のモデルをそのまま残し、一覧に Tachyon のモデルを追加します（[Codex](docs/clients.ja.md#codex) はコマンドライン版、デスクトップ版、エディターの拡張機能に対応）
- ツール呼び出し（通常のチャット上で模擬）、ファイル添付（画像、PDF、Office ファイル）、Web 検索、`stop_sequences`、ストリーミング / 非ストリーミングの応答
- 1 つの会話のターン間で同じ Tachyon のチャットを使い回し、毎回新しい部分だけを送信
- Claude Code、Codex、OpenCode の設定を書き換え・復元するルーティングスイッチ。アプリが消えた場合はウォッチドッグが設定を復元
- 社内プロキシ：Windows と macOS の WPAD / PAC 検出、プロキシが 407 を返す間の再試行
- Confluence、Jira、Bitbucket（Data Center）、Backlog、SharePoint、SMB ファイルサーバーを検索・読み取りする MCP サーバー（`/mcp`）
- システムの WebView でのログイン（社内 SSO）、リクエストログ、使用量ページ、トレースログ、英語 / 日本語 / 中国語の画面

## Knowledge MCP

Knowledge MCP は、**Claude Code**・**Codex**・**OpenCode**・**Kiro** から社内のシステムを、あなた自身の権限で検索・閲覧できるようにするアプリです。パソコン上の MCP サーバー（`/mcp`）として動きます。Tachyon のワークスペースは不要で、ツールが使うモデルも変わりません。

```
Claude Code / Codex / OpenCode / Kiro ──MCP──▶ Knowledge MCP (127.0.0.1:8787) ──▶ Confluence, Jira, …
```

- Confluence、Jira、Bitbucket（Data Center）、Backlog、SharePoint、SMB ファイルサーバー、パソコンに保存されている Teams のメッセージをまとめて検索。Office ファイルと PDF はテキストとして読み取り
- 各システムにはアプリ内で 1 回ログインするだけで接続でき、インストール済みのツールに検索を自動で登録
- モデルが行った検索と読み取りをすべて一覧表示

Tachyon to API にも同じ機能があります。2 つのアプリは設定を共有し、同時に動くのは一方だけです。Tachyon to API を起動すると引き継ぎます。[Knowledge MCP](docs/knowledge-mcp.ja.md) を参照してください。

## ナレッジ検索ライブラリ

検索機能はアプリに組み込まず、両方のアプリが実行時に読み込みます。`crates/knowledge` からビルドします（`knowledge_library.dll` / `libknowledge_library.dylib`）。検索と読み取り、MCP プロトコル、トークン、ファイルの索引、ツールへの登録はライブラリが、ウィンドウ、トレイ、HTTP サーバー、設定ファイルはアプリが受け持ちます。

- インターフェースは JSON を渡す 6 つの C 関数です（[`crates/shared/src/knowledge/abi.rs`](crates/shared/src/knowledge/abi.rs)）。メッセージは [`protocol.rs`](crates/shared/src/knowledge/protocol.rs) にあります。アプリは `ABI` の番号が同じライブラリだけを読み込みます。
- `npm run dev` と `npm run dev:mcp` は、先にライブラリをビルドします。インストーラーにはリリース版が入ります。アプリの `cargo build` ではビルドされないので、`crates/knowledge` か `crates/shared` を変更したら `npm run library` を実行してください（デバッグ版をデバッグ版のアプリの隣に作ります）。
- 両方のアプリが使うそのほかのコード：`crates/shared`（Tauri に依存しない部分）、`crates/desktop`（Tauri の部分）、`ui/`（画面）。

## この版に含まれないもの

このリポジトリは非公開のリポジトリから生成されています。それと比べて、この版には次の違いがあります。

- **インストーラー、リリース、自動アップデートはありません**：自分でビルドしてください（下記）。アップデートの確認はオフです。
- **上限の実測はありません**：モデルごとのメッセージ上限の値と、アプリ内の実測機能は含まれていません。**設定 → 詳細 → コンテキスト上限** で自分の値を入力するまで、すべてのモデルに `catalog/models.json` の既定値が使われます。
- **社内向けの既定値はありません**：ナレッジ検索の各システムのアドレスはプレースホルダー（`example.com`）です。設定で入力してください。

[`docs/`](docs/) のページは非公開版の利用者向けマニュアルから画像とインストールのページを除いたものです。そのため、この版にはないインストーラーやアップデートに触れているページがあります。

## ビルドと実行

Node.js 20.19 以上または 22.12 以上と、Rust（stable、edition 2024）が必要です。Windows ではさらに Visual Studio Build Tools の C++ ツールと WebView2、macOS では Xcode Command Line Tools が必要です。

```sh
npm install
npm run dev                            # Tachyon to API を実行（開発ビルド）
npm run dev:mcp                        # Knowledge MCP を実行（開発ビルド）
cargo test                             # テストはオフラインで、偽の Tachyon を相手に実行されます
```

自分用のインストーラー（`target/release/bundle/` に作成。ライブラリも入ります）：

```sh
npm run installer                      # 両方のアプリ
npm run installer -- tachyon-to-api    # Tachyon to API だけ
npm run installer -- knowledge-mcp     # Knowledge MCP だけ
```

## 初回の起動

### Tachyon to API

1. **設定 → 詳細 → Tachyon** で、**ワークスペース** を自分の Tachyon ワークスペースの ID にします（既定の `your_workspace` はプレースホルダーです）。Tachyon のアドレスが既定と違う場合はアドレスも変更します。
2. ログインウィンドウで Tachyon にログインします（ログインしていないときはアプリが開きます。**状態** ページにもログインボタンがあります）。
3. **状態** ページで Claude Code、Codex、OpenCode のいずれかのスイッチをオンにし、新しく `claude`、`codex`、`opencode` のセッションを始めます。
4. 任意：社内ナレッジを検索するには、**設定 → 詳細 → Confluence・Jira・Bitbucket・Backlog・SharePoint のアドレス** でアドレスを設定し、**接続** ページで各システムに接続します。

### Knowledge MCP

1. **設定 → 詳細設定 → Confluence・Jira・Bitbucket・Backlog・SharePoint のアドレス** に自分の環境のアドレスを入力します（既定値はプレースホルダーです）。
2. **接続** ページで各システムのボックスをクリックしてログインします。最初の接続が完了すると、**MCP** スイッチが自動でオンになります。
3. Claude Code・Codex・OpenCode・Kiro で新しいセッションを始めます。

### 設定の場所

設定はアプリの設定フォルダー（`io.github.fyellow123.tachyon-to-api`）の `config.toml` に保存され、両方のアプリで共通です。どちらも既定で `127.0.0.1:8787` で待ち受けます。

## ドキュメント

### Tachyon to API

| ページ | 内容 |
|---|---|
| [クイックスタート](docs/quick-start.ja.md) | 初回の起動から Claude Code / Codex / OpenCode でモデルを選ぶまで |
| [アプリの使い方](docs/using-the-app.ja.md) | トレイアイコン、ログイン、メインウィンドウ、通知 |
| [Claude Code・Codex・OpenCode](docs/clients.ja.md) | ルーティングスイッチ、クライアントのインストール、既定のモデルと effort |
| [ファイル、Web、回答の言語](docs/files-and-web.ja.md) | 添付ファイル、Web 検索と取得 |
| [設定、デバッグモード、ログ](docs/settings.ja.md) | すべての設定、トレースログ、ファイルの場所 |
| [仕組み](docs/how-it-works.ja.md) | 構成、既知の制限 |

### Knowledge MCP

| ページ | 内容 |
|---|---|
| [Knowledge MCP クイックスタート](docs/quick-start-mcp.ja.md) | 初回の起動から最初の検索まで |
| [Knowledge MCP](docs/knowledge-mcp.ja.md) | メインウィンドウ、トレイアイコン、設定、Tachyon to API と一緒に使う場合 |

### 両方のアプリに共通

| ページ | 内容 |
|---|---|
| [社内ナレッジ検索](docs/knowledge-search.ja.md) | MCP による Confluence、Jira、Bitbucket、Backlog、SharePoint、ファイルサーバーの検索 |
| [社内プロキシの環境で使う](docs/company-proxy.ja.md) | プロキシの見つけ方、407 エラー |
| [よくある質問](docs/faq.ja.md) | 症状別 |

## ライセンス

[MIT](LICENSE)
