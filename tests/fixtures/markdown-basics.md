# H1 一级标题
## H2 二级标题
### H3 三级标题
#### H4 四级标题
##### H5 五级标题
###### H6 六级标题

普通正文 normal **粗体 bold** *斜体 italic* ***粗斜体 both*** ~~删除线~~ `inline code`

下划线形式：__bold__ _italic_；转义：\*literal\*；实体：&copy; &amp; &#65;

[普通链接](https://example.com "title")；<https://example.com>；https://example.com

软换行 first
second

硬换行 first\
second

---

Setext heading
==============

Setext subheading
-----------------

> 一级引用 **bold**
>
> > 二级引用
> >
> > - 引用内列表

- 一级 A
  - 二级 B
    - 三级 C
- 一级 D

3. 从三开始
4. 第二项
   1. 嵌套编号
   2. 嵌套编号二

- [ ] 待办 **bold**
- [x] 完成 ~~done~~
  - [ ] 嵌套待办

```rust
fn main() {
    println!("hello");
}
```

    indented code
    second line

| 左对齐 | 居中 | 右对齐 |
| :--- | :---: | ---: |
| **粗体** | *斜体* | 123 |
| `code` | [link](https://example.com) | 4567 |
| ~~删除~~ | A<br>B | 89 |
| [Example][ref] | ***both*** | 10 |

引用链接：[Example][ref]；折叠：[ref][]；快捷：[ref]

[ref]: https://example.com "Reference"

脚注文字[^1]。

[^1]: 脚注内容 **bold**

HTML: <b>bold</b> <em>italic</em> <u>underline</u>

换行 HTML: A<br>B

![local image](markdown-basics.svg)

END
