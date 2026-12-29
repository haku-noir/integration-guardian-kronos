# Integration Guardian Kronos（IGK）

[English](README.en.md)

Work Manager Hades（WMH）、Agent Commander Zeus（ACZ）、Knowledge Broker Poseidon（KBP）をつないだときに、正しく動くかを確かめる試験のリポジトリです。製品間の約束の原本も、ここに置きます。

3製品を使うために、このリポジトリは要りません。

約束の束 `0.9-r17` と全155シナリオ（12の製品をまたぐ決まり）をWindowsで合格済みです。Linux・macOSおよび実物AIでの配布候補試験は、今後の予定です。

## 置いてあるもの

| 場所 | 内容 |
|---|---|
| [contracts/](contracts/README.md) | 製品間の約束、3製品の入出力の形と例、公開範囲の計算の試験データ。写し方と直し方もここにある |
| `crates/` | 試験の道具（Rust）。代役は `crates/stand-in`、中継役は `crates/relay`、進行役は `crates/runner` に置く |
| `tools/repo-guard/` | コミットしてはいけないものを調べる道具 |
| [docs/design.md](docs/design.md) | 試験の設計。道具、製品をまたぐ決まり、10のシナリオ群、合否の決め方 |

## ライセンス

Apache License 2.0。著作権者は haku-noir です。
