# E0：几何读取清单与单元表

对应 [sena-nana/NanaUI#454](https://github.com/sena-nana/NanaUI/issues/454) 阶段 1 第一项。基线 `5396919b`，行号以它为准，路径相对 `crates/nana-ui-runtime/src/`。

问题：Issue 里的单元模型能否覆盖命中、无障碍、提取三处的全部几何读取？

## 1. 结论

**Issue 原来的模型不够，修正后可以覆盖。**

- 原模型的 8 个单元（Local、Frame、Style、Visual、Children、Scroll、Overlay、Viewport）装不下现有读取。需要补 7 个单元，并把 Children 扩成 Tree、去掉 Overlay（第 2 节）。
- 只补单元还不够：有 5 类读取改变的是命题本身（第 4 节）。其中两类会让 T1、T3 按原文不成立，必须先改。
- 修正后，`check_reads.py` 收集到的读取全部有归属。它是近似检查，盲区见第 6 节，因此这个结论的依据是「脚本 + 人工通读」，不是证明。
- 清点中找到一处真实漏标：`ListItem`（第 5 节），已修复。

## 2. 单元表

| 单元 | 内容 | 存储位置 | 相对 Issue |
| --- | --- | --- | --- |
| `Local(n)` | 局部盒 | `nodes.local_layout` | 不变 |
| `Frame(n)` | 参照系 | `nodes.layout_frame` | 不变 |
| `Tree(n)` | 父、子列表与次序、种类、所属文档；文档根集合 | `record.hierarchy.*`、`kind`、`document`、`live_document_roots` | 由 `Children` 扩成 |
| `Style(n)` | 三份不同的样式，见下 | `record.style.layout`、`resolved_layout`、`resolved`、继承的书写方向 | 需拆分 |
| `Visual(n)` | 组件 visual、painter、自绘节点、叠层宿主与挂载 | `nodes.widget_visual` 等 | 不变 |
| `Scroll(n)` | 滚动偏移 | `nodes.scroll_offset` | 不变 |
| `Viewport(d)` | 文档视口 | `invalidation.document_viewports` | 不变 |
| `Presence(n)` | 挂载、脱离、inert、正在关闭的表面 | `record.mount`、`tree.detached`、`motion.surface_presence`、`inert_nodes` | **新增** |
| `Published(n)` | 已发布的布局结果：裁剪父级、内容盒、粘性盒、parts | `nodes.published_layout` | **新增** |
| `ScrollArea(n)` | 滚动范围 | `nodes.scroll_metrics`、`scroll.content_bounds` | **新增** |
| `Motion(n)` + 时钟 | 变换、长度等叠加，以及取样时刻 | `motion.presentation`、`animation_now` 等 | **新增**，接管原 `Overlay` 的动画部分 |
| `Inline(n)` | 行内父级与原子盒 | `nodes.inline_parent`、`inline_record` | **新增** |
| `Content(n)`、`Env` | 文字、语义、选区；主题、焦点、指针、文字后端 | `nodes.text_*`、`nodes.accessibility`、`invalidation.theme*`、`input.*` | **新增**，各作一个粗粒度单元 |

`Overlay(n)` 去掉。「`n` 是不是展开菜单的内容」由 `Tree(n)` 与 `Visual(parent)` 决定（`parent_triggered_overlay`），`triggered_overlays`、`select_menus` 只是它的索引。

**`Style` 不能当一个单元。** 三份样式由不同代码读取：

| 读哪份 | 例子 |
| --- | --- |
| 作者样式 `style.layout` | `is_scroll_container`、`walked_pointer_events`、`own_z_index` |
| 解析后 `resolved_layout` | `clip_parent_of`、`sticky_translation`、`NodeSpace` |
| 呈现样式 `presented_layout_style` | 命中与无障碍的变换和裁剪；还读父 visual、动画、挂载 |

第三份不是存储，是派生量，按读集展开即可。前两份要分开计版本，否则漏声明会被「反正读过 Style」盖住。

## 3. 读取清单

角色：**投影**决定值，**调度**决定谁重算。读法：值、控制（只用于分支）、集合（否定或存在性）、记忆。

派生量不设单元，展开成基础单元：

| 派生量 | 函数 | 展开 |
| --- | --- | --- |
| 页面原点 | `walked_layout_origin_in`、`remembered_page_origin` | 整条参照系链的 `Local`、`Frame`、`Tree` |
| 粘性偏移 | `world/sticky.rs:50` | 到最近裁剪或 fixed 祖先为止，每层的 `Local`、`Frame`、`Style`、`Scroll`、`Published`；自身 `Style`；`Viewport` |
| 裁剪父级与裁剪链 | `world/clip_chain.rs:38`、`:84` | 有结果时读 `Published`，没有时现算 `Style`、`Visual(parent)`、`Tree` |
| 窗口投影 | `world/hit_test/space.rs:428` | 全部祖先的 `Local`、`Frame`、`Style`、`Scroll`、`Motion`、`Published` |
| 自身变换 | `world/presentation.rs:673` | `Local`、`Style`、`Motion`、时钟、`Visual`、`Viewport` |

### 3.1 无障碍

| 函数（`world/accessibility/`） | 角色 | 单元 | 读法 |
| --- | --- | --- | --- |
| `accessibility_hidden` `project.rs:10` | 投影 | 祖先链 `Content`、`Inline`、`Tree` | 值、记忆 `hidden` |
| `accessibility_tree_is_plain` `project.rs:75` | 投影 | 全部节点的 `Presence`、`Tree`、`Style`，多个全局计数 | 集合、控制 |
| `project_accessibility_node` `project.rs:102` | 投影 | 自身全部单元；每个孩子的 `Presence`、`Tree`、`Style`、`Local` | 值、集合（过滤孩子） |
| `compute_accessibility_bounds` `bounds.rs:108` | 投影 | 自身盒与变换；裁剪祖先的 `Visual`（模态表面） | 值、控制 |
| `accessibility_ancestor_transform` `bounds.rs:166` | 投影 | 祖先链 `Local`、`Frame`、`Style`、`Scroll`、`Motion`、`Visual`、`Viewport` | 值、记忆 `transforms` |
| `accessibility_clip` `bounds.rs:393` | 投影 | 裁剪链及各层的盒、样式、变换 | 值、记忆 `clips` |
| `box_axis_aligned`、`space_of` `space.rs:212`、`:370` | 投影 | 祖先链 `space`、`Scroll`、`Visual(parent)` | 控制、记忆 `aligned`、`spaces` |
| `make_bounds_relative`、`offset_bounds_in_parent` `frames.rs:28`、`:272` | 投影 | `Local`、`Frame`、`Tree`、父级 `Scroll`；退路读双方页面原点 | 值；退路里页面原点只作控制 |
| `reach_moved_pins`、`reach_turned_pins`、`reach_moved_subtree` `pins.rs:25`、`:99`、`:156` | 调度 | `space_pins` 索引、`space`、`Frame`、`Tree`、`Style` | 集合、控制 |
| `keeps_relative_bounds` `pins.rs:261` | 调度 | 自身与父级的 `Frame`、`space`、`Style`、`Scroll`、`Visual` | 控制（D2、D3 在这里） |
| `cacheable_…`、`reuse_moved_accessibility_node` `delta.rs:402`、`:423` | 调度 | `Visual`、`Content`、`Presence`、`Tree`、`Frame`、`Local` | 跨帧保留值，需自带读集 |

### 3.2 命中

| 函数（`world/hit_test/`） | 角色 | 单元 | 读法 |
| --- | --- | --- | --- |
| `build_hit_entries_reaching` `build.rs:179` | 投影 | 自身 `Local`、`Frame`、`Tree`、`Style`、`Scroll`、`Presence`、`Visual`、`Motion`、`Viewport`；父级交来的变换；模态、菜单、painter 另读页面原点 | 值、控制 |
| 同上，`plain_layout` | 投影 | 全局计数与索引 | 集合，只选快路径 |
| 粘性、逃逸盒 | 投影 | 上表的粘性偏移、裁剪父级、窗口投影 | 值；条目标 `pinned` |
| `rebuilt_hit_entry` `in_place.rs:297` | 投影 | 以上，加**父条目的保留值** `Held(parent)` | 值、控制 |
| `plain_hit_origin_of` `in_place.rs:673` | 投影 | `Local`、`Frame`、`Tree`、自身 `Held` | 值、控制 |
| `patch_hit_branch` `patch.rs:82` | 投影、调度 | `Held(parent)`、父级 `Scroll`、`space`、`Tree`、文档根 | 值、控制 |
| `pinned_hit_entries_under` `in_place.rs:453` | 调度 | `pinned` 索引、祖先链 `Tree` | 集合 |
| `apply_hit_origin_runs` `in_place.rs:13` | 调度 | 自身 `Held` 加位移；首次才与 `Local` 逐位核对 | 值 |
| `shift_hit_test_scroll` `scroll.rs:36` | 调度 | `Held`、位移、`sticky_nodes` 索引 | 集合（D1 在这里） |

### 3.3 提取

| 函数 | 角色 | 单元 | 读法 |
| --- | --- | --- | --- |
| `extract_node_memo` `world/extraction.rs:102` | 投影 | 自身全部单元；`Presence`、`Inline`、继承颜色沿祖先链 | 值、记忆 |
| 其中 `layout` 字段 | 投影 | 页面原点 | 值；保留记录里允许过期 |
| 其中 `z_index` `:20` | 投影 | `Style`、`Visual(parent)`、`Motion`（拖动预览） | 值、集合 |
| 其中 `extracted_layout` `world/layout_results.rs:31` | 投影 | `Published`、`ScrollArea`、`Viewport` | 值 |
| `local_widget_paint` `world/layout_boxes.rs:228` | 投影 | `Local`、`Style`、`Published`、`Visual`、`Env`、`Content`，**以及子盒**（第 5 节） | 值 |
| `custom_paint` `:451` | 投影 | 尺寸、`Env`、状态 | 记忆，键即声明读集 |
| `extract_move_memo` `:1210` | 投影 | `Local`、`Frame`、`Published`、`Presence` | 值 |
| `keeps_select_menu` `:1190` | 调度 | 菜单表面在字段坐标里的位置 | 值比较 |
| `settle_layout_moves` `world/mutation/apply_topology.rs` | 调度 | `page_bound` 索引、祖先链 `Tree` | 集合 |

## 4. 模型必须改的地方

1. **读自己的保留值（影响 T3）。** 命中的局部重建从父条目取变换与滚动位移（`live_child_seed`），`Published` 也是一层保留值，裁剪链从它读。所以 `P_c` 不只是 `σ` 的函数。改法：把 `Held_c(n)` 列为单元，证明按树深归纳，并要求同一批里父先于子。
2. **「相等」不都是逐位（影响 T1、T3）。** 改成每个消费者一个等价关系 `≈_c`：
   - 命中：有滚动位移的条目经解码后比较，只到舍入误差。
   - 提取：页面原点不比；`style`、`extracted_layout`、`compositor` 三个字段是已知会过期的豁免（`KEPT_RECORD_UNCHECKED`，`extraction.rs:1266`）；渲染器读不到的样式差别也不算。
   - 无障碍的相对 bounds 仍按逐位处理。
3. **全局计数是摘要，不是依赖。** `z_index_nodes == 0`、`clip_visuals == 0`、`has_*` 只用来选快路径。改法：不设单元，换成两条义务：计数与逐节点事实一致；快慢两条路径结果相同。若把它们当普通单元，任何一处 `z-index` 变化都会让全部节点「读集已变」，C2 会被误报淹没。
4. **值没变就保留是合法规则。** 展开的下拉菜单读页面位置，但只要菜单表面落点相同就保留（`local_select_menu_surface`）。改法：允许声明派生单元，按派生值比较版本。C2 要认得这种保留理由。
5. **几何会反馈回状态。** `SelectVisual` 里的 `menu_room` 由布局结果算出，再写回 `Visual`（`stale_select_menu_rooms`）。它在投影前收敛，T3 的转移要加上「反馈写入」这一步。

另有两点归检查器处理，不改命题：

- `geometry_frame` 是求值的参数，不是单元。它决定盒按页面还是按自身坐标给出，应算进 `P_c` 的参数和记忆的键。
- `local_select_menu_room`（`world/geometry/mod.rs:21`）直接读视口与页面原点，不触发现有的 `geometry_read_page`。这是有意的，C3 要把它列进白名单。

## 5. 现有声明与找到的漏标

`D_c` 现在分散在五种机制里：

| 机制 | 声明了什么 |
| --- | --- |
| `NodeSpace` 位与 `space_pins`、`page_bound` | 不随父级偏移的节点 |
| `VisualRole::READS_PAGE`、`MENU_ROOM` | 绘制读页面 |
| `paint_depends_on_child`、`paint_depends_on_placement` | 绘制读子盒、读自己在父级里的位置 |
| `sticky_nodes`、`HitEntry::pinned` | 读祖先滚动与几何 |
| 布局结果发布时标脏 | 读 parts 与内容盒 |

组件 visual 里读取**其他节点**盒子的地方，逐个对照声明：

| 组件 | 读取 | 声明 | 判定 |
| --- | --- | --- | --- |
| 分段控件 `selection.rs:588`、`:640` | 选项盒 | `paint_depends_on_child` | 有 |
| 菜单表面 `popover.rs:974` | 菜单项盒 | `paint_depends_on_child` | 有 |
| 模态框 `overlay_surfaces.rs:2217` | `body` 盒 | `paint_depends_on_child` | 有 |
| 模态框 `overlay_surfaces.rs:2195` | `title_content` 盒 | 无直接声明，经 `Published` 的 Header part 标脏 | 实测会标脏 |
| 列表行、状态行的 parts `list_item.rs:408`、`feedback.rs:1902` | 槽位盒 | 经 `Published` | 按代码判断有，未实测 |
| 空状态 `feedback.rs:1219` | `action` 盒 | 无 | 没找到绘制使用它的地方，未实测 |
| **列表行 `list_item.rs:474`** | **`content` 槽位盒** | **无** | **漏标，已复现并修复** |

**`ListItem` 漏标。** 行高固定为 40、带 `content` 槽位时，把槽位高度从 20 改成 30：槽位盒变了，行的 `widget_paint` 也变了，但行没有进 `render_extraction`。

- 现有守卫 `check_records_kept_unmarked` 在这个场景下会断言失败（字段 `widget_paint`）；之前没有测试走到这里。所以它**不能**算作「检查器抓到、守卫抓不到」的 E2 证据。
- 影响是看得见的：行下的图标按这个文字盒对齐。槽位顶端对齐时，图标停在旧位置，差 5px；槽位居中时中心不变，所以不显现。本清单最初写「没有看到可见后果」，那是错的。
- 漏标有**两层**，只修一层图标仍然不动：
  1. Runtime：行没有标脏。已补 `ListItemVisual::paint_depends_on_child`。
  2. Scene：行的记录换了，读它文字盒的子图标没有重建。这一层与列表行无关，凡是文字盒、字号或行高变了而图标没有重新提取的父节点都会遇到。已改为比较 `AdjacentText`，读取与判定用同一个函数。
- 回归测试：`scene_contracts` 的 `a_rows_icon_follows_the_content_slot_it_stands_beside`，与冷启动的场景比较。

第二层在本清单之外：`UiScene` 自己也保留结果，也跨节点读取，是又一个同类消费者。E0 没有清点它的读取。

它说明 C1 的价值在于：不需要有人先想到这个场景，光比对读取和声明就能指出来。

## 6. 核对办法与盲区

```bash
python3 research/geometry-dependencies/check_reads.py --sites
```

脚本从三个消费者的投影入口，以及组件 visual 的方法，沿调用图展开，收集触达的存储字段；有字段没归类或入口函数不见了就以非零退出。去掉一个单元的归类、改掉一个入口名，它都会失败。

它不是证明：

- 按**函数名**连调用图，同名函数合并，所以会多报；宏展开和闭包变量改名可能漏报。
- `STOP` 里的常见名字不往下跟。
- 只覆盖投影，不覆盖第 3 节标为「调度」的函数，那部分靠人工通读。
- `ProjectionMemo` 等局部记忆表不是存储字段，也靠人工。
- 只查字段有没有归类，不查每个节点实际读了哪些单元。那是 C1 的事。

本次没有纳入：指针查询时现读的状态（`candidates.rs`、`query.rs`）。它们不保留结果，没有失效问题。`interaction_region.rs` 的窗口区域快照则会跨帧保留，以 `region_epoch` 为键，是第四个同类消费者；建议阶段 1 不做，先记下。

## 7. 对后续步骤的影响

- **纸面证明**：先按第 4 节改 T1、T3 的表述，再写。
- **C1 首个接入点**：仍选无障碍。它的相对 bounds 是逐位的，不读自己的保留值，跨帧缓存只有一处，最接近原模型。命中要处理 `Held`，提取要处理豁免字段，都更难。
- **C2**：没有摘要规则（第 4 节第 3 条）和派生单元（第 4 条）就不要开，否则误报无法收敛。
