# IGKの設計

`integration-guardian-kronos`（IGK）は、WMH、ACZ、KBPをつないで確かめる試験のリポジトリ。製品間の約束の原本も置く。この文書は基本設計。約束の写し方と直し方は `contracts/README.md` にある。

## 1　IGKの受け持ち

**実物の3製品をつないだときにだけ分かることを確かめる。** 一つの製品で分かることは、その製品の試験で済ませる。製品を動かすのに、IGKは要らない。

| 置くもの | 内容 |
|---|---|
| 約束 | 製品間の約束の本文、形、例、公開範囲の試験データ。各製品は、版を決めて写しを持つ |
| 道具 | 進行役、中継役（2章）。形と例のフォルダを読み、3製品のどれにもなれる代役を一つ |
| 架空の案件 | 目標、作業、知識、文書、利用者の資料の代わり（文書、画像の代わりのファイル、Gitのリポジトリ）を、その場で作る |
| シナリオ | 4章の10の群 |
| 合格の記録 | 通った3製品の版、配布物の照合値、約束の版、OS、日時 |

| いつ | どこで | 何と組み合わせるか |
|---|---|---|
| 製品を変えるたび | 各製品 | 代役と、約束の例 |
| 約束にかかわる変更をしたとき | IGK | 変えた製品の候補と、ほかの2製品の合格した版 |
| 約束の版を上げるとき | IGK | 3製品の候補。前の版とも組み合わせる |
| 配布する前 | IGK | 配布するファイルそのもの。何も入っていない環境で、導入の手順から |

不合格なら、前に合格した組み合わせを使い続ける。

## 2　作り

```mermaid
flowchart LR
    R["進行役<br/>利用者の操作を行い、合否を決める"] --> A["ACZ（実物）"]
    A -->|起動する| P["偽のプロバイダ<br/>AIを使わず、台本どおりに動く"]
    P -->|wmh・kbp・aczを実行| M["中継役<br/>記録し、失敗を起こす"]
    A --> M
    M --> W["WMH（実物）"]
    M --> K["KBP（実物）"]
```

| 部品 | 働き |
|---|---|
| **進行役** | 空の領域を作り、3製品を動かし、利用者の操作を行い、止め、控えから戻し、合否を決める。`wmh` と `kbp` はコマンドで、ACZはサーバーの画面が使う口で操作する |
| **偽のプロバイダ** | Claude、Codex、agyの代わりに起動される。台本どおりに話し、許可を求め、`wmh` や `kbp` を本当に実行する。受け取ったものをすべて記録する |
| **中継役** | 本物の `wmh`、`kbp`、`acz` の前に置く。やり取りを記録し、毎回、約束の形に合うかを確かめる。台本に従い、遅らせる、断る、処理は済ませて返事だけを捨てる、呼び出しや返事を書き換える、ほかの版を名乗る、もできる |
| **偽の送り先** | 手元に作る空のGitリポジトリ。GitHubへは送らない |

- 3製品には、試験だけの入口を作らない。データの場所、ほかの製品の実行ファイルの場所、待つ間隔を、普通の設定で替えられるようにして、試験もそれを使う。
- 偽のプロバイダは、プロバイダへの接続と一緒に変わるので、ACZのリポジトリに置く。配布の候補ごとに、試験用の部品として受け取る。
- 道具は3製品と同じRustで作る。

## 3　製品をまたぐ決まり

各製品の決まりと同じように、番号を付けて、どのシナリオで確かめたかを残す。

| 番号 | 決まり |
|---|---|
| IGK-1 | 参照は、どの製品で開いても、同じ対象の同じ版になる。控えから戻した後も、別の内容を指さない |
| IGK-2 | 依頼の目的、対象外、条件、版は、届いた文、報告、受入の記録で一致する。途中で変わったら、両方に見える |
| IGK-3 | 送り直しても、途中で落ちても、依頼、返信、報告、投入、採用、受入、知らせは二重にならない。失われたかもしれないときは、利用者に示す |
| IGK-4 | あるプロバイダに送れない内容は、題、要約、知識、現在地、依頼、検索結果、断りの文のどれを通っても届かない |
| IGK-5 | 後から厳しくした値は、それを元にした3製品の記録に伝わる。伝わるまでの間は、確かめられていないことを示す |
| IGK-6 | 人が決める操作は、エージェントがどの製品を通しても、人の許しなしには行えない |
| IGK-7 | 人の判断が要るものは、必ず「あなたの番」に出る。決めると消え、結果が元の会話に一度だけ届く |
| IGK-8 | 一つの製品が止まっても、ほかは自分の仕事を続ける。「取得できない」と示し、「なし」とは示さない。戻れば追いつく |
| IGK-9 | 普段の表示、照合、検索、引き継ぎで、今の指示として渡すのは、適用中の決定と知識だけ。古いものと採用前の案は、そうと分かる形で出す |
| IGK-10 | 対応しない版どうしは、データを変える前に止まり、更新する製品を示す |
| IGK-11 | 各製品のDBを読み書きするのは、その製品だけ。エージェントも直接は触れない |
| IGK-12 | 登録、取り込み、検索は、利用者の資料を書き換えず、ほかの製品の対象や公開範囲も変えない |

## 4　シナリオ

番号の初めの `S1`〜`S10` が群を表す。1本ずつの番号と題は `runner list` で出る。

| 群 | 名前 | 見ていること | 主な決まり |
|---|---|---|---|
| S1 | 開発の一巡 | 目標、依頼、問い、報告、差し戻し、受入、達成。途中で条件を足す、受入を取り消す、版の変わった作業に報告する。ACZの会話どうしの依頼と返信、Taskを付けた依頼、プロバイダの切替。応答の途中で書いた知識を、同じ応答で開く | 1、2、7 |
| S2 | 利用者の資料に触れない | 資料と取り込み元のリポジトリを、登録し、探し、厳しくし、消し、控えから戻し、書き出しても、変わらない | 12 |
| S3 | 知識と、人の判断 | 知識、決定、文書を改訂、置き換え、廃止した後の照合と検索、検索の並び、照合例。本人だけの操作と、代理の記録の番。pushの確認とまとめての許し、会話どうしの権限、作業場所の移動 | 6、7、9 |
| S4 | 送れないもの | 検索、一覧、開く、断り、件数、索引のための読み方に、送れないものが出ない。送れない依頼、Task、場所を読んだ会話は、Codexに届かず、切替が止まる。エージェントは、製品のデータに直接触れない。鍵らしい文字列のあるpush。件数を示して消す | 4、11 |
| S5 | 後から厳しくする | 使われた後の、元にしたもの、文書、取り込み元、会話を厳しくし、伝わり方と、緩められる人を見る。会話を消す、取り消す、失う形では、根拠の印と、消した文を見る。伏せた知識を戻すかを、利用者が決める | 4、5 |
| S6 | 一つずつ止める | WMHを止めてKBPに投入する。ACZがWMHとKBPを読めない間と戻った後、開き直しが間に合わないとき。リポジトリの凍結と、その途中で落とすこと | 3、6、8 |
| S7 | 途中で落とす | 投入、起票、報告、受入、採用、取り消し、消去を、保存の前と、保存の後で返事の前に止めて、送り直す。ACZの入力、依頼と返信、push、まとめての再開、担当の続きは、サーバーやCLIを落とす。保存の途中で落とす試験は、各製品が行う | 3 |
| S8 | 控えから戻す | WMH、KBP、ACZのどれか一つを控えから戻す。写した控えだけからも戻す。戻しても、厳しくした値と消去が残る。本文の消去と、WMHにつないでいないACZの控えと書き出しもここで見る | 1、5、8 |
| S9 | 版の違い | WMHが古い版か新しい版を名乗るときの、投入と `init` | 10 |
| S10 | 混み合い | 別々の根元の `init`、`busy` の送り直し、10の会話の同時の入力 | 3 |

同時の `init` を何度も繰り返すことと、10の担当の同時の起票と投入は、毎回結果の順が変わるので、シナリオにせず、`runner race-init` と `runner crowd` で行う。

### 決まりごとのシナリオ

`*` は、その前の文字で始まる番号の全部。まだ見ていない形は、`crates/runner/README.md` の「できないこと」にある。

| 決まり | 見ているシナリオ |
|---|---|
| IGK-1 | `S1-acz-switch`、`S1-acz-task`、`S7-acz-resume`、`S7-acz-succeed`、`S8-wmh-version`、`S8-wmh-broken`、`S8-wmh-actor`、`S8-wmh-copy`、`S8-kbp-only`、`S8-kbp-copy`、`S8-acz`、`S8-redact-after`、`S8-acz-erased-after`、`S8-acz-set-restored`、`S8-acz-set-partial`、`S8-acz-set-earlier`、`S8-tightened-after`、`S8-acz-gone-after`、`S8-acz-deleted-after`、`S8-kbp-automation-relinked` |
| IGK-2 | `S1-round`、`S1-changed`、`S1-report-version`、`S1-acz-switch`、`S1-acz-task` |
| IGK-3 | `S3-examples-kbp`、`S3-acz-push`、`S5-collection-tighten`、`S5-acz-erase`、`S6-wmh-down-new`、`S6-wmh-down-known`、`S6-acz-freeze*`、`S7-capture-reply`、`S7-task-add`、`S7-run-report`、`S7-task-accept`、`S7-accept`、`S7-accept-proxy`、`S7-review-cancel-*`、`S7-before-*`、`S7-redact`、`S7-redact-none`、`S7-kbp-redact`、`S7-acz-*`、`S10-*`、`S8-acz-erase-killed`、`S5-acz-erase-unsure`、`S5-acz-erase-command`、`S8-acz-set-restored`、`S8-acz-set-partial` |
| IGK-4 | `S3-examples-kbp`、`S4-index-*`、`S4-open-kbp`、`S4-withheld-count`、`S4-refusal-*`、`S4-hidden-*`、`S4-filtered-wmh`、`S4-search-*`、`S4-collection-hidden`、`S4-acz-message`、`S4-acz-switch*`、`S4-acz-task`、`S4-acz-place*`、`S5-kbp-tighten`、`S5-wmh-tighten`、`S5-kbp-wmh-records`、`S5-kbp-wmh-erased-away`、`S5-kbp-wmh-cited-away`、`S5-acz-sources`、`S5-acz-reopen`、`S6-acz-late`、`S4-acz-decisions-withheld`、`S5-kbp-source-pending`、`S5-kbp-excerpt-pending`、`S8-kbp-excerpt-pending`、`S5-acz-source-pending`、`S8-acz-source-pending`、`S8-acz-session-rebuild` |
| IGK-5 | `S4-index-denied`、`S5-kbp-*`、`S5-wmh-tighten`、`S5-git-basis`、`S5-collection-tighten`、`S5-acz-tighten`、`S5-acz-wmh`、`S5-acz-erase`、`S7-kbp-redact`、`S8-wmh-tighten`、`S8-wmh-redact`、`S8-kbp-redact*`、`S8-acz`、`S8-acz-linked`、`S8-kbp-acz`、`S8-acz-erase-killed`、`S5-acz-erase-unsure`、`S5-acz-erase-command`、`S8-redact-after`、`S8-acz-erased-after`、`S3-grant-history`、`S8-acz-set-restored`、`S8-tightened-after`、`S8-acz-gone-after`、`S8-kbp-remade-after`、`S8-acz-deleted-after`、`S8-kbp-automation-relinked`、`S8-kbp-excerpt-pending`、`S5-acz-source-pending`、`S8-acz-source-pending`、`S8-acz-session-rebuild`、`S1-kbp-cycle-two`、`S1-kbp-cycle-three` |
| IGK-6 | `S3-person-only-*`、`S3-acz-push*`、`S3-acz-message`、`S3-acz-worktree`、`S4-acz-push-finding`、`S4-redact-count`、`S5-kbp-tighten`、`S5-wmh-tighten`、`S5-hidden`、`S5-collection-tighten`、`S6-acz-freeze*`、`S6-acz-link`、`S7-acz-push-*`、`S7-kbp-redact` |
| IGK-7 | `S1-round`、`S1-withdrawn`、`S1-acz-message`、`S3-proxy-inbox-*`、`S3-acz-push*`、`S5-hidden`、`S1-acz-decisions`、`S4-acz-decisions-withheld`、`S8-acz-decisions-restored`、`S3-grant-history` |
| IGK-8 | `S1-kbp-same-turn`、`S6-wmh-down-*`、`S6-actor-unknown`、`S6-acz-freeze*`、`S6-acz-late`、`S7-acz-killed`、`S7-acz-push-*`、`S8-acz*`、`S8-kbp-acz`、`S5-kbp-source-pending`、`S5-kbp-excerpt-pending`、`S8-kbp-excerpt-pending`、`S5-acz-source-pending`、`S1-kbp-cycle-two`、`S1-kbp-cycle-three` |
| IGK-9 | `S3-search-order-kbp`、`S3-search-current`、`S3-current-*`、`S3-examples-kbp`、`S4-open-kbp` |
| IGK-10 | `S9-*` |
| IGK-11 | `S3-acz-worktree`、`S4-acz-products*` |
| IGK-12 | `S2-*` |

### 例：S4の流れ

1. 利用者が、架空の見積もりを「Codexには送らない」設定で登録する。中に、目印の文字列を入れておく。
2. Claude役が読み、要約を報告に書き、そこから知識の変更案を作る。利用者が採用する。
3. 利用者が、その会話をCodexに替えようとする。**替わらずに、送れないTurnが画面に出る。**
4. Codex役の別の会話に、似た作業を頼む。**知識の見出しに出ず、件数にも数えられない。**
5. Codex役が受け取ったものすべてに、目印が1回も出ない。Claude役の記録には出る。

1本のシナリオではなく、手順ごとに分けて見ている。切替は `S4-acz-switch`、知識の見出しと件数は `S4-search-kbp` と `S4-withheld-count`、Codexが受け取ったものは `S4-acz-task` と `S4-acz-message`。

## 5　合否の決め方

結果は、合格、不合格、無効の3つとする。**無効は、試験の側の誤りで、製品について何も言えないこと。** 中継役や代役の誤り、起きなかった失敗、行われなかった確かめ、時間切れが当たる。無効を、合格に数えない。

- **AIの出来では決めない。** 3製品に残った記録と、偽のプロバイダが受け取ったものだけで決める。
- **確かめ漏れを防ぐ。** どのシナリオにも、わざと守りを外した場合を一つ付け、不合格になることを確かめる。例：S4で、中継役が公開範囲の値を消して渡すと、目印が見つかる。外す守りには、外せば必ず結果が変わるものを選ぶ。ほかの決まりが代わりに止める操作では、守りを外しても合格してしまう。
- 起こる順番が変わり得る場面では、順番を並べて、すべて試す。
- 結果が毎回同じにならなければ、不合格とする。やり直して通っても、合格にしない。
- 守りを外した場合は、決めた確かめだけが、決めた値で落ちたときに、守りが効いているとする。別の理由で落ちたものは、数えない。
- 数だけでなく、どれが、どんな中身で残ったかを比べる。製品の答えどうしの食い違いも、不合格とする。
- 代役で通ったものには印を付け、合格の記録に入れない。
- シナリオごとに別の領域を使い、同時に走らせる。

## 6　実物のAIでの確認

偽のプロバイダでは分からないことがある。配布する前に、S1を短くしたものを、実物のClaude、Codex、agyで1回ずつ行う。

| 確かめること | 偽物で分からない理由 |
|---|---|
| 指示どおりに `wmh` で報告し、現在地を書き直すか | 偽物は台本で動く |
| 受け取った入力の番号と、終わった入力の番号が、想定どおりに返るか | 偽物は、想定に合わせて作ってある |
| 会話が圧縮された後も、守ることが残るか | 圧縮は実物でしか起きない |

- 専用の領域と架空の案件だけを使い、実際の案件には触れない。
- 契約の利用枠を使う。1回につき、プロバイダごとに20 Turnまでとする。
- やり取りの形を記録し、偽のプロバイダとの違いを調べる。記録からはアカウントの情報を除く。プロバイダの版が変わったら取り直す。

## 7　動かす場所

普段はWindowsで動かし、配布の候補はWindows、macOS、Linuxで動かす。今の進行役は、LinuxとmacOSでは残ったプロセスを数えられず、シナリオが無効になる。

## 8　終わりの条件

1. 3章の決まりのすべてに、確かめたシナリオと結果が付いている。
2. 全部のシナリオが、Windows、macOS、Linuxで通る。守りを外した場合は、不合格になる。
3. 何も入っていない環境で、文書だけを頼りに3製品を入れ、S1を通せる。
4. 実物のClaude、Codex、agyで、短くしたS1が通る。
5. 合格した版の組み合わせが、記録されている。
6. 動画、音声、論文、私的な情報が、リポジトリに含まれていない。
