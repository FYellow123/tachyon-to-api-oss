# Tachyon to API（オープンソース版）

[English](README.md) | 日本語 | [中文](README.zh-CN.md)

Tachyon to API は、Tachyon GenAI ワークスペースの Web チャットを **Claude Code**・**Codex**・**OpenCode** のモデルとして使えるようにするアプリです。Windows と macOS のトレイに常駐し（Rust + Tauri 2、画面は React）、パソコン上で **Anthropic Messages API**（`/v1/messages`）と、Codex 用の Responses API を提供して、各リクエストをあなた自身のログインで Tachyon に渡します。スイッチ 1 つで Claude Code、Codex、OpenCode の接続先をこのアプリに切り替え、オフにすると設定を元に戻します。

```
Claude Code / Codex / OpenCode ──▶ Tachyon to API (127.0.0.1:8787) ──▶ Tachyon
```

> **非公式です。** このプロジェクトは Tachyon の提供元が作成・承認・サポートしているものではありません。Tachyon の Web アプリと同じ Web API を使っており、この API はいつでも変わる可能性があります。所属組織のルールと Tachyon の利用規約が認める場合にだけ使ってください。

## できること

- Claude Code と Codex の `/model`、OpenCode のモデル一覧に Tachyon のチャットモデルを表示（effort も指定可能）
- Claude Code と Codex は、それ自体にログインしていなくても使えます。ログイン済みの場合はログインと元のモデルをそのまま残し、一覧に Tachyon のモデルを追加します（[Codex](docs/clients.ja.md#codex) はコマンドライン版、デスクトップ版、エディターの拡張機能に対応）
- ツール呼び出し（通常のチャット上で模擬）、ファイル添付（画像、PDF、Office ファイル）、Web 検索、`stop_sequences`、ストリーミング / 非ストリーミングの応答
- 1 つの会話のターン間で同じ Tachyon のチャットを使い回し、毎回新しい部分だけを送信
- Claude Code、Codex、OpenCode の設定を書き換え・復元するルーティングスイッチ。アプリが消えた場合はウォッチドッグが設定を復元
- 社内プロキシ：Windows と macOS の WPAD / PAC 検出、プロキシが 407 を返す間の再試行
- Confluence、Jira、Bitbucket（Data Center）、Backlog、SharePoint、SMB ファイルサーバーを検索・読み取りする MCP サーバー（`/mcp`）
- システムの WebView でのログイン（社内 SSO）、リクエストログ、使用量ページ、トレースログ、英語 / 日本語 / 中国語の画面

## Knowledge MCP

`apps/knowledge-mcp` は、社内ナレッジ検索だけを独立させたアプリです（ルーティングなし）。`npm run installer -- knowledge-mcp` でビルドできます。どちらのアプリも検索機能をライブラリ（`crates/knowledge`）として読み込み、設定を共有します。同時に動くのは一方だけで、Tachyon to API を起動すると Knowledge MCP から引き継ぎます。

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
npm run dev                            # 開発ビルドを実行（dev:mcp は Knowledge MCP）
npm run installer                      # 自分用のインストーラーを作成（target/release/bundle/）
cargo test              # テストはオフラインで、偽の Tachyon を相手に実行されます
```

## 初回の起動

1. **設定 → 詳細 → Tachyon** で、**ワークスペース** を自分の Tachyon ワークスペースの ID にします（既定の `your_workspace` はプレースホルダーです）。Tachyon のアドレスが既定と違う場合はアドレスも変更します。
2. ログインウィンドウで Tachyon にログインします（ログインしていないときはアプリが開きます。**状態** ページにもログインボタンがあります）。
3. **状態** ページで Claude Code、Codex、OpenCode のいずれかのスイッチをオンにし、新しく `claude`、`codex`、`opencode` のセッションを始めます。
4. 任意：社内ナレッジを検索するには、**設定 → 詳細 → Confluence・Jira・Bitbucket・Backlog・SharePoint のアドレス** でアドレスを設定し、**接続** ページで各システムに接続します。

設定はアプリの設定フォルダー（`io.github.fyellow123.tachyon-to-api`）の `config.toml` に保存されます。プロキシは既定で `127.0.0.1:8787` で待ち受けます。

## ドキュメント

| ページ | 内容 |
|---|---|
| [クイックスタート](docs/quick-start.ja.md) | 初回の起動から Claude Code / Codex / OpenCode でモデルを選ぶまで |
| [アプリの使い方](docs/using-the-app.ja.md) | トレイアイコン、ログイン、メインウィンドウ、通知 |
| [Claude Code・Codex・OpenCode](docs/clients.ja.md) | ルーティングスイッチ、クライアントのインストール、既定のモデルと effort |
| [社内プロキシの環境で使う](docs/company-proxy.ja.md) | プロキシの見つけ方、407 エラー |
| [ファイル、Web、回答の言語](docs/files-and-web.ja.md) | 添付ファイル、Web 検索と取得 |
| [社内ナレッジ検索](docs/knowledge-search.ja.md) | MCP による Confluence、Jira、Bitbucket、Backlog、SharePoint、ファイルサーバーの検索 |
| [設定、デバッグモード、ログ](docs/settings.ja.md) | すべての設定、トレースログ、ファイルの場所 |
| [よくある質問](docs/faq.ja.md) | 症状別 |
| [仕組み](docs/how-it-works.ja.md) | 構成、既知の制限 |

## ライセンス

[MIT](LICENSE)
