# mameo

Windows 向けの超軽量・低遅延な Push-to-Talk 型 音声入力ツールです。  
常駐メモリは約 15MB、単一プロセス・単一バイナリで静かに動作し、Groq Whisper API（`whisper-large-v3-turbo`）による爆速の文字起こしを提供します。

---

## 主な特徴

- **超軽量・単一プロセス**: 常駐メモリ約 15MB。Electron や重い GUI フレームワークを一切使わず、単一バイナリのみで完結。
- **低遅延 (Sub-second)**: キーを離してから約 0.3 秒で自動入力（Groq Whisper Turbo 利用）。
- **Push-to-Talk 方式**: 指定キー（デフォルト: `Right Alt`）を押している間だけ録音し、離すと即座に入力。
- **エディタ・アプリ個別設定**: フォーカス中のアプリに応じて動作を切り替え可能（例: 通常アプリは `Ctrl+V` で即時貼り付け、Emacs や端末では誤爆を防ぐためクリップボード格納のみ）。
- **プロンプト & ハルシネーション抑制**: Markdownで文字起こしの指示や専門用語を指定し、Whisper 特有の無音ノイズ（「ありがとうございました」等）の自動破棄。
- **タスクトレイ常駐**: システムトレイアイコンから設定の呼び出し、再読み込み、終了が可能。
- **多重起動防止**: Named Mutex による安全な単一インスタンス動作。

---

## 導入方法

### 方法 A: リリースバイナリを利用する（推奨）
1. Releases から最新の `mameo-vX.X.X-windows-x64.zip` をダウンロードして解凍します。
2. 任意のフォルダ（例: `C:\Tools\mameo`）に配置します。
3. ZIP には `portable.flag` が含まれており、設定は exe と同じフォルダに保存されます。

#### リリース ZIP の作成
`v*` 形式のタグ（例: `v0.1.0`）を GitHub に push すると、GitHub Actions が Windows x64 用のリリースビルドを行い、`mameo-v0.1.0-windows-x64.zip` のような ZIP を GitHub Release に添付します。ZIP には `mameo.exe`、`mameo-config.exe`、`portable.flag`、README、ライセンス、標準プロンプトを含みます。

### 方法 B: ソースからビルドする

開発環境でのビルド・配置・再起動は、実行中の `mameo.exe` を終了してから行います。PowerShell でリポジトリのルートに移動し、次を実行してください。

```powershell
Get-Process mameo -ErrorAction SilentlyContinue | Stop-Process -Force
cargo build --release --bin mameo --bin mameo-config
New-Item -ItemType Directory -Force "$HOME/bin/mameo" | Out-Null
Copy-Item target/release/mameo.exe "$HOME/bin/mameo/mameo.exe" -Force
Copy-Item target/release/mameo-config.exe "$HOME/bin/mameo/mameo-config.exe" -Force
Start-Process "$HOME/bin/mameo/mameo.exe"
```

この手順で `mameo.exe` を停止し、ビルドした実行ファイルを `~/bin/mameo`（通常は `C:\Users\<ユーザー名>\bin\mameo`）へ配置して、Mameo を起動します。設定アプリ単独の起動は `cargo run --release --bin mameo-config` です。
ポータブル版として使う場合は、`portable.flag` を実行ファイルと同じフォルダに配置してください。`cargo build` はフラグを自動コピーしません。

---

## 初期設定

### 1. API キーを取得する

使用する文字起こしサービスの公式サイトでアカウントを作成し、API キーを発行します。料金・無料枠・利用条件は各サービスの最新案内を確認してください。

| サービス | API キー取得先 | Windows 環境変数名 |
|---|---|---|
| Groq | [Groq Console - API Keys](https://console.groq.com/keys) | `GROQ_API_KEY` |
| Gemini | [Google AI Studio - API keys](https://aistudio.google.com/app/apikey) | `GEMINI_API_KEY` |
| Soniox | [Soniox Console](https://console.soniox.com/) の API Keys | `SONIOX_API_KEY` |

API キーは設定画面や `config.toml` には入力しません。Windows のユーザー環境変数として登録します。PowerShell で、使うサービスのコマンドを実行し、`ここに取得したAPIキー` を実際のキーに置き換えてください。

```powershell
[Environment]::SetEnvironmentVariable("GROQ_API_KEY", "ここに取得したAPIキー", "User")
[Environment]::SetEnvironmentVariable("GEMINI_API_KEY", "ここに取得したAPIキー", "User")
[Environment]::SetEnvironmentVariable("SONIOX_API_KEY", "ここに取得したAPIキー", "User")
```

利用しないプロバイダーのコマンドは実行不要です。設定後は、環境変数を読み込ませるため **Mameo と設定アプリを終了してから起動し直してください**。API キーは秘密情報として扱い、他人と共有したり、リポジトリやログへ貼り付けたりしないでください。

### 2. プロバイダー・モデルを設定してテストする

`mameo-config` の「設定」タブで、使用するプロバイダー（Groq / Gemini / Soniox）を選び、モデル名を入力します。初期値は `config.toml` の `groq_model` / `gemini_model` / `soniox_model` に保存されている値です。モデル名は各サービスで利用可能なものを指定してください。

「接続テスト」を押すと、リポジトリに含まれる固定音声 `test-data/transcriptiontest.wav` を選択中のサービスへ送信します。実際のマイク音声は送信しません。結果は「未検証」「テスト中…」「成功」「失敗」で表示されます。API キーが未設定・無効、モデル名の誤り、権限・通信エラーなどは失敗となります。テストは実際の API リクエストなので、各サービスの料金・利用枠が適用される場合があります。

テストの文字起こし結果またはエラーは、設定フォルダの `diagnostics/api-test-<プロバイダー>-<時刻>.log` に保存され、設定画面に保存先が表示されます。ログには API キーを保存しません。失敗時はログを確認してください。

### 3. 起動
`mameo.exe` を実行します。コンソール画面は開かず、タスクバーの通知領域（タスクトレイ）に赤い丸アイコンが表示されます。

---

## 使い方

1. メモ帳、ブラウザ、エディタなど、入力したい場所をクリックしてカーソルを置きます。
2. **`Right Alt`（右 Alt キー）** を押しながらマイクに向かって話します。
3. 話し終えたらキーを離します。約 0.3 秒でカーソル位置に入力されます。

---

## 設定とカスタマイズ

タスクトレイのアイコンを右クリックすると、各種ファイルを直接開くことができます。

### 設定ファイル (`config.toml`)
保存先は起動時に決まり、`config.toml`・指示ファイルで共通です。

- exe の隣に `portable.flag` がある場合: exe と同じフォルダ（ZIP・ポータブル版）。フラグの本文は任意で、空ファイルでも構いません。
- フラグがない場合: `%APPDATA%\mameo`（通常インストール・Store版）。フォルダがなければ作成します。

Store版には `portable.flag` を同梱しません。exe の隣に `config.toml` があっても、フラグがなければそちらは使いません。保存先を切り替えても設定の自動移動や削除は行いません。必要な設定・指示ファイルは使用するフォルダへコピーしてください。フラグの追加・削除後はアプリを再起動してください。トレイの「設定フォルダを開く」で実際の保存先を確認できます。

ファイルが存在しない場合だけ初期設定を生成します。既存ファイルは起動・再読み込み時に上書きしません。省略した項目には既定値を使い、構文エラーや読み取り失敗の場合はファイルを保持したまま、その回は既定値で動作します。

```toml
trigger_key = "RightAlt"        # 録音キー: "RightAlt", "RightControl", "RightShift"
microphone_device = "default"    # Windows の既定。個別のデバイスは画面から選択
microphone_mode = "on_demand"   # "on_demand", "timeout", "always"
microphone_keepalive_minutes = 5
language = "ja"                 # 言語: "ja", "en", "auto"
llm_prompt_file = "llm-jp-normal.md" # API に渡す指示ファイル（空欄で指示を無効化）
transcription_provider = "groq" # "groq", "gemini", "soniox", "local"
ollama_formatting = false      # ローカル文字起こし後に整形する場合は true
ollama_model = "gemma4:e2b-it-q4_K_M"
groq_model = "whisper-large-v3-turbo" # 環境変数 GROQ_API_KEY を使用
gemini_model = "gemini-3.8-flash"    # 環境変数 GEMINI_API_KEY を使用
soniox_model = "stt-rt-v5"           # 環境変数 SONIOX_API_KEY を使用
restore_clipboard = true        # ペースト後にクリップボード履歴を復元するか
debug_transcription = false    # true で録音・認識結果を保存（原因調査用）
default_paste_mode = "auto"     # "auto" (Ctrl+V), "copy_only", "ctrl_y" (Ctrl+Y)

# アプリ個別設定（プロセス名で判定）
[[app_rules]]
process_name = "emacs.exe"
paste_mode = "ctrl_y"           # Emacs の C-y (yank) で自動挿入
```

既存の設定では、設定アプリで `emacs.exe` の貼り付けモードを `ctrl_y` に変更して保存します。
Emacs では `C-h k C-y` で `yank` の割り当てを確認できます。
`yank` が Windows のクリップボードを読むには `select-enable-clipboard` を有効にします。

### 指示ファイル (`llm-言語-種別.md`)

使用中の設定フォルダに UTF-8 の Markdown ファイルを置き、`config.toml` の `llm_prompt_file` で指定します。例えば `llm-jp-normal.md`、`llm-jp-lecture.md`、`llm-en-normal.md` のように、言語と用途を名前に含めて切り替えられます。ファイル名から言語を自動判定することはなく、API の言語指定には `language` を使います（日本語は `ja`）。

別ソフトの `mameo-config` の「プロンプト」タブでも、設定フォルダにある `llm-*.md` の選択、新規作成、本文の編集ができます。選択はその場で `llm_prompt_file` に保存され、次回の録音と次回起動時に使われます。本文は「プロンプトを保存」で保存してください。未保存の本文がある場合は、保存するまで別ファイルへ切り替えられません。日本語・英語の標準プロンプトは初回表示時に存在しない場合だけ作成し、既存ファイルは上書きしません。英語の音声を入力する場合は、設定タブの言語も `en` にしてください。

### ローカル文字起こし（Whisper / Ollama）

設定アプリで「文字起こしエンジン」を「ローカル（Whisper）」にし、録音の言語を指定します。Windows の `%LOCALAPPDATA%\Programs\whisper.cpp` に `Release\whisper-cli.exe` と多言語モデル `ggml-base.bin` を配置してください。録音終了後に Whisper を CPU で実行します。処理用の一時 WAV とテキストは処理後に削除します。

「Ollama で句読点と改行を整える」をオンにすると、文字起こし結果をこのPCの Ollama（`127.0.0.1:11434`）に渡します。初期モデル名は `gemma4:e2b-it-q4_K_M` です。整形に失敗した場合や、元の語句が変わった場合は Whisper の結果を貼り付けます。設定アプリの「ローカル動作テスト」で同梱 WAV を処理して結果を確認できます。

### 入力マイクと起動方式

設定アプリの「入力マイク」またはタスクトレイの右クリックメニューから、接続中のマイクや「Windows の既定」を選べます。トレイからの選択はその場で保存します。個別に選んだマイクが切断されると通知が表示され、再接続するか選び直すまで録音を開始できません。録音中に変更したマイク設定はキーを離した後に適用します。

- `on_demand` はキーを押してからマイクを開き、離すと解放します。既存設定で起動方式を省略した場合もこの動作です。
- `timeout` は最初の録音からマイクを開き、最後にキーを離してから指定した分数（初期値は5分）だけ維持します。次の録音を終えるたびに維持時間を数え直します。
- `always` はアプリの起動中、マイクを維持します。

待機中に取得した音声はその場で破棄します。維持中は Windows にマイク使用中と表示されることがあり、電池の消費、Bluetooth ヘッドセットの通話モードによる音質低下、他のアプリとのマイクの競合が起こる場合があります。

冒頭の欠落を確認するには、同じマイクで `timeout` の最初の録音と、維持時間内の次の録音を比べます。キーを押した直後に同じ短い文を話し、診断 WAV の冒頭を聞き比べてください。診断を有効にすると録音と文字起こし結果を保存します。比較後は `debug_transcription = false` に戻してください。

`llm-jp-lecture.md` の本文例:

```markdown
基本的に日本語を話しています。
あいまいな場合は、一番近い日本語を返してください。
話者は大学で環境経済学を教えているので、その関係の専門用語をよく使います。
```

Groqには本文をWhisperの `prompt` として渡します。Geminiの汎用音声モデルには、録音と文字起こしの指示、本文をまとめて渡します。Whisperの結果を別のLLMで補正する二段階の構成ではありません。

指示ファイルは送信前に読み込むので、本文の編集は次の録音から反映されます。設定の変更は約1.5秒で自動反映、またはトレイの「設定の再読み込み」で反映できます。既存の設定に `llm_prompt_file` がない場合は `llm-jp-normal.md` を使います。指定ファイルがなければ既定の日本語の指示で自動生成し、生成・読み取りに失敗した場合も既定の指示にフォールバックします。空の本文なら追加の指示は送信しません。

### 専門用語・表記の指定

辞書機能は廃止しました。専門用語や希望する表記は、使用中のプロンプト本文に記載してください。例えば「スライドブイは Slidev、クオートは Quarto と表記してください」と指定できます。認識結果の文字列置換は行わず、指定が反映されるかは認識モデルによります。既存の `DICT.csv` は削除しませんが、読み込み・生成・監視は行いません。

設定アプリは「設定」「プロンプト」の2タブです。起動中にもう一度開くと、既存ウィンドウを前面に出します。設定フォルダの `llm-*.md` は起動時と起動中に1秒間隔で検出し、ドロップダウンへ反映します。トレイの「設定フォルダを開く」で保存先を確認できます。

---

## Groq / Gemini / Soniox の切り替え

設定は `[[app_rules]]` より前のトップレベルに記述してください。既存の設定に新しい項目がなくても、これまでどおり Groq Turbo を使います。ファイルは自動で書き換えません。

```toml
transcription_provider = "gemini"
gemini_model = "gemini-3.8-flash"
language = "auto"
```

Geminiは環境変数 `GEMINI_API_KEY` を使います。環境変数を追加した後はアプリを再起動してください。プロバイダーやモデルの設定変更は約1.5秒で自動反映し、次の録音から使います。音声入力をサポートするモデルを指定してください。モデル名やキーのエラーで別のプロバイダーに自動切り替えはしません。

`gemini_model = "gemini-3.5-transcribe"` も使用できます。この専用モデルは `verbatim` モードで発話の繰り返しを保持します。自由文のMarkdown指示は専用モデルには渡しません。自由文のカスタマイズを使いたい場合は汎用音声モデルを指定してください。専用モデルでは `ja` を `ja-JP`、`en` を `en-US` に変換し、`auto` では言語ヒントを省略します。

Geminiには録音を1回のリクエストで送ります。JSONとbase64音声を含めて20MB未満に制限し、WAVが14MBを超える場合は送信せずエラーにします。新しいSDKや常駐プロセスは追加していません。

保存済みWAVで比較する場合:

```powershell
cargo run --example transcribe_wav -- gemini gemini-3.8-flash "C:\path\recording.wav" "C:\path\mameo"
```

このコマンドは文字起こしと所要時間を表示し、貼り付けやconfigの保存はしません。診断JSONにも使用した `provider` と `model` を記録します。

### Sonioxを試す

[Soniox Console](https://console.soniox.com/) でAPIキーを発行し、環境変数 `SONIOX_API_KEY` に設定してアプリを再起動してください。

```toml
transcription_provider = "soniox"
soniox_model = "stt-rt-v5"
language = "auto"
```

SonioxではMarkdown本文を認識用コンテキストとして渡します。`auto` では言語ヒントを省略します。`ja` などを指定しても、それ以外の言語は制限しません。暫定結果は貼り付けず、確定トークンだけを連結します。

アプリではキーを押した時点でワーカーがSonioxへ接続し、録音中からモノラルPCM音声を送信・認識します。キーを離すと200ms分の無音を追加して手動確定を要求し、確定結果を貼り付けます。接続確立前の音声は上限付きキューに保持します。キューが満杯なら録音を中止し、欠けた音声の認識結果は貼り付けません。キー監視・音声キャプチャ上で通信やファイル読み込みを行いません。接続先は米国の標準エンドポイントで、接続は録音ごとに作成・終了します。

Sonioxでは録音中の無音も送信されますが、全てデジタル無音だった録音や0.2秒未満の録音の結果は貼り付けません。GroqとGeminiは引き続きキー解放後の録音送信方式です。

同じWAVで比較する場合:

```powershell
cargo run --example transcribe_wav -- soniox stt-rt-v5 "C:\path\recording.wav" "C:\path\mameo"
```

録音中の送信を模擬してキー解放後の待ち時間を測る場合は、`soniox` を `soniox-stream` に置き換えます。モノラル16bit PCMのWAVを20msずつ実時間で送り、`After simulated key release` に入力終了から確定までの時間を表示します。通常の `soniox` は録音全体をまとめて送る比較用です。

## 認識の繰り返し・誤変換の調査

`config.toml` のトップレベル（`[[app_rules]]` より前）に `debug_transcription = true` を設定すると、設定フォルダの `diagnostics` に録音ごとの WAV と JSON を保存します。WAV を聞いて実際の録音を確認し、JSON の `raw_text` でAPIの認識結果を確認できます。API に失敗した場合は WAV だけが残ります。

録音音声と文字起こし内容がディスクに保存されるため、調査が終わったら `false` に戻し、不要な診断ファイルを削除してください。自動削除は行いません。既定では無効です。

Sonioxの診断JSONの `timing` には `connection_ms`（接続時間）、`release_to_finalize_request_ms`（実際のキー解放から送信待ちの音声を送り切って確定要求するまで）、`finalize_ms`（確定要求から結果まで）、`release_to_result_ms`（実際のキー解放から結果まで）を記録します。これらには診断保存・貼り付け後の画面反映時間は含みません。

Groq・GeminiではAPIに送る前に前後の完全な無音（サンプル値が厳密に0）を除去します。全て無音なら送信せず、診断ファイルも生成しません。小声を保持するため音量しきい値は使わず、発話の途中の無音は残します。診断 WAV はこの処理後の送信音声です。Sonioxの診断WAVは録音中に送った音声で、確定用に追加した200msの無音は含めません。

## Windows 起動時に自動起動させる場合

1. `mameo.exe` のショートカットを作成します。
2. `Win + R` を押し、`shell:startup` と入力してスタートアップフォルダを開きます。
3. 作成したショートカットをそのフォルダに配置します。

---

## ライセンス

MIT License
