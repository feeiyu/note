use note_comments::{Comment, Review, storage};
use std::{fmt::Write, fs, path::PathBuf};

pub struct Fixture {
    _directory: tempfile::TempDir,
    pub path: PathBuf,
    pub source: String,
    pub caret: usize,
    pub top_row: usize,
}

impl Fixture {
    pub fn new(threads: usize, inside: bool) -> Self {
        const SECTIONS: usize = 2048;
        assert!(threads <= SECTIONS);
        let target = if inside {
            (threads / 2) * SECTIONS / threads
        } else {
            SECTIONS / 2
        };
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("review.md");
        let mut source = String::new();
        let mut quotes = Vec::new();
        let mut caret = 0;
        let mut top_row = 0;
        for i in 0..SECTIONS {
            let section = source.len();
            write!(source, "## 审阅章节 {i:05}\n\nEdit target {i:05}: ").unwrap();
            if i == target {
                caret = source.chars().count() + 4;
                top_row = source[..section].bytes().filter(|&b| b == b'\n').count();
            }
            source.push_str("ABCDEFGHIJKLMNOPQRSTUVWXYZ 0123456789.\n\n");
            let start = source.len();
            if inside && i == target {
                caret = source.chars().count() + 1; // between the two characters in 条目
            }
            write!(source, "条目 {i:05}").unwrap();
            quotes.push(start..source.len());
            writeln!(
                source,
                "：用 **加粗**、*斜体*、`inline_code` 和 [文档](#summary) 混合排版。这里有一段较长的正文，用于测试窗口换行。重复阅读时应能保持滚动和光标移动平稳。

> 引用说明：这一段不属于后面的清单。

- [ ] 检查任务 {i:05}
  - 嵌套列表及 `value`
- [x] 验证结果

| 指标 | 采样 | 备注 |
| :--- | ---: | :--- |
| 延迟 | {i} | **待测** |
| 行数 | 25 | `N` |

```rust
fn sample_{i:05}() -> usize {{
    let value = {i};
    value + 1
}}
```
"
            )
            .unwrap();
        }
        fs::write(&path, &source).unwrap();
        let rope = text::Rope::from_str(&source);
        let mut review = Review::default();
        for j in 0..threads {
            let i = j * SECTIONS / threads;
            let mut message = Comment::local(format!("请复核第 {i:05} 节的结论。"));
            message.author = "tester".into();
            review.add(&rope, quotes[i].clone(), message).unwrap();
        }
        if threads != 0 {
            storage::write(&storage::path_for(&path), &review, None).unwrap();
        }
        Self {
            _directory: directory,
            path,
            source,
            caret,
            top_row,
        }
    }
}
