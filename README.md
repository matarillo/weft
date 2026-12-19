# Weft

Weft は、Rust と GPUI で開発した Windows 向けの日本語 Git クライアントです。
コミット履歴や差分の確認、変更のステージング、コミットなどを画面上で行えます。

![Weft の履歴画面](docs/images/history.png)

使い方は [Weft ユーザーガイド](docs/README.md) をご覧ください。

## ビルドと実行

Windows で [Rust 公式のインストール手順](https://rust-lang.org/ja/tools/install/) に沿って開発環境を整えます。
以下のコマンドはリポジトリのルートで実行してください。

### 開発時の実行

```powershell
cargo run
```

### リリースビルド

```powershell
cargo build --release
```

既定の出力先は `target\release\weft.exe` です。

## ライセンス

[MIT ライセンス](LICENSE)
