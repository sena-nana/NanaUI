# E0：几何读取清单与单元表

对应 [sena-nana/NanaUI#454](https://github.com/sena-nana/NanaUI/issues/454) 阶段 1 第一项。基线 `5396919b`，行号以它为准，路径相对 `crates/nana-ui-runtime/src/`。

问题：Issue 里的单元模型能否覆盖命中、无障碍、提取三处的全部几何读取？

## 1. 结论

**Issue 原来的模型不够，修正后可以覆盖。**

- 原模型的 8 个单元（Local、Frame、Style、Visual、Children、Scroll、Overlay、Viewport）装不下现有读取。需要补 7 个单元，并把 Children 扩成 Tree、去掉 Overlay（第 2 节）。
- 只补单元还不够：有 5 类读取改变的是命题本身（第 4 节）。其中两类会让 T1、T3 按原文不成立，必须先改。
- 修正后，`check_reads.py` 收集到的读取全部有归属。它是近似检查，盲区见第 6 节，因此这个结论的依据是「脚本 + 人工通读」，不是证明。
- 清点中找到一处真实漏标：`ListItem`（第 5 节），已修复。
- `UiScene` 是第四个消费者，后来补查（第 8 节）：它的整表级声明是完整写出的，逐节点图元没有；找到三类真实漏标，已修复（8.6）。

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

第二层属于 `UiScene` 自己的保留结果，清点见第 8 节。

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

本次没有纳入：指针查询时现读的状态（`candidates.rs`、`query.rs`）。它们不保留结果，没有失效问题。`interaction_region.rs` 的窗口区域快照则会跨帧保留，以 `region_epoch` 为键，是又一个同类消费者；建议阶段 1 不做，先记下。

## 7. 对后续步骤的影响

- **纸面证明**：先按第 4 节改 T1、T3 的表述，再写。
- **C1 首个接入点**：仍选无障碍。它的相对 bounds 是逐位的，不读自己的保留值，跨帧缓存只有一处，最接近原模型。命中要处理 `Held`，提取要处理豁免字段，都更难。
- **C2**：没有摘要规则（第 4 节第 3 条）和派生单元（第 4 条）就不要开，否则误报无法收敛。

## 8. Scene 的读取（补查）

基线 `bd44a307`，路径相对 `crates/nana-ui-scene/src/scene/`。

### 8.1 它保留什么

Scene 的输入不是 `UiWorld`，而是提取出来的节点记录。它保留两类结果，声明方式完全不同：

| 保留结果 | 声明 | 现有核对 |
| --- | --- | --- |
| 整表：文档次序、绘制次序、投影表、剔除索引、帧计划 | `change.rs` 的 `reads`：每张表写明哪些变化位使它失效 | `audit_retained_projection`，每次增量后与新建的表比较（debug） |
| 逐节点图元 | 分散：`CONTENT`、`RECLASSIFIED`、`BAKED_OPACITY` 三个重建位，`origin_bound`、`offset_bound` 两个索引，`AdjacentText` | 只有 `audit_moved_primitives`，而且只在**移动**后、只查移动的子树 |

第一类已经接近本方案要的样子。漏标全部在第二类：图元在自身坐标里，多数祖先变化确实不用重建，但构建时烘焙进去的值没有一处统一写明。

### 8.2 构建图元时读别的节点

| 读什么 | 函数 | 烘焙成什么 | 谁来重建 | 判定 |
| --- | --- | --- | --- | --- |
| 祖先的裁剪 | `ancestor_state_mut` `ancestors.rs:123` | `clips` 前缀 | 不需要，绘制时从投影表重取 | 有 |
| 祖先的不透明度 | 同上、`visual_ancestor_opacity` `:243` | `opacity`、是否隐藏 | `BAKED_OPACITY`，只到树上的后代 | 有；见下方说明 |
| **祖先的 3D 变换** | 同上 | **背面是否隐藏** | **无** | **漏标 A** |
| **祖先的裁剪、变换、滚动** | `emit_node_text` `primitives.rs:1324` | **逐字过渡的可视区** | **`origin_bound` 只管移动，且重投影不重算它** | **漏标 B** |
| 祖先是否为图标或 SVG | `inside_ancestor_glyph_mut` `:834` | 是否隐藏 | `BAKED_OPACITY` | 有 |
| 父节点的文字盒 | `icon_y_aligned_to_adjacent_text` | 图标的 y | `AdjacentText` | 有（刚修） |
| **父节点有没有文字、是什么文字** | `parent_already_paints_text` `component_text.rs:121` | **文字子节点画不画** | **无** | **漏标 C** |
| 页面原点 | `rebuild_layout` 等 | 发丝线取整、painter 变换、行内对象 | `origin_bound`、`offset_bound` | 有 |
| 视觉父级 | `effective_visual_parent` `slots.rs:183` | 不透明度与裁剪取自哪条链 | `RECLASSIFIED` | 有 |
| 所在模态框的 `z_index` | `resolve_overlay_mount_z` `primitives.rs:6` | 图元的 `z_index` | 无 | 会过期，但排序对浮层现算，也没找到绘制端读取它；按代码判断无影响 |
| 层叠祖先 | `group_prefix_memo` `paint_order.rs:143` | 排序键 | `PAINT_ORDER` 整体重排 | 有 |
| 焦点环、阴影 | `focus_ring`、`effects` | 图元几何 | 约定换主题会重新提取全部节点 | 按约定有 |

不透明度一行的说明：若某节点的视觉父级不是它树上的祖先，祖先不透明度变成 0 时它不会隐藏。直接喂给 Scene 的增量能复现，但 Runtime 只产生指向树上祖先的视觉父级（`resolve_overlay_mount`），所以产品路径走不到。Scene 的接口没有写明这个前提。

### 8.3 三类漏标

都经 `RuntimeDocument` 端到端复现，做法是把增量更新后的场景与直接按最终状态建的场景比较。以下是修复前（`bd44a307`）的行为，修法见 8.6。

**A. 3D 翻面。** 卡片设 `backface_visibility: hidden`，在 `rotate_y` 0° 与 180° 之间切换。

- 翻到背面：卡片自己消失，**里面的内容还在画**。
- 翻回正面：卡片出现，**内容不出现**。
- 卡片在别的节点里、由外层翻转时，卡片本身也不更新。
- 动画途中的翻转没有测：构建时用的是样式里的变换，不是动画当前值。

**B. 逐字过渡的可视区。** 文字带入场或退场遮罩时，构建会算出文字在祖先裁剪里露出的部分。

- 裁剪框高度从 200 改成 10：可视区仍是 24.6 高，应为 10；反过来也一样。
- 裁剪框滚动 8px：可视区仍从 0 开始，应从 8 开始。
- 该字段的说明写着「包含当前滚动偏移」，所以这不是有意的取舍。画面上的后果是遮罩按错误的区域铺开；只核对了数值，没有渲染对比。

**C. 文字子节点。** 父节点自己有文字时，由父节点画，文字子节点不画。

- 父节点的文字清空：子节点**不出现**。
- 父节点补上文字：子节点仍在画，**同一段文字画两遍**。
- 复现用的是直接写节点的接口；没有确认哪个现成组件会走到。

### 8.4 对方案的影响

1. **分两层证明。** Scene 的状态是节点记录，不是 `UiWorld`。T1、T3 对每一层各写一遍，再用「提取的 `≈_c` 不影响 Scene」把两层接起来。提取允许过期的三个字段 Scene 都会读，这一步需要专门论证，目前没有（8.7）。
2. **Scene 纳入阶段 1，排在无障碍之后**（2026-12-30 决定）。三类漏标都是「读了别的节点，但没有声明」，正是 C1 要抓的。写入口主要在 `apply_delta` 一处（动画改组时另有一处），便于接入。
3. **这三处不能充当 E3 证据。** 它们是人工清点发现的。但可以并入 E2 的缺陷集：上面列出的触发方式，现有守卫都没有报错，因为图元只在移动后才核对。例外是写回归测试时发现的另一种触发：把内容从背面朝前的卡片里移出来，debug 断言会直接报错。这比 `ListItem` 那处更能说明现有守卫的缺口。
4. 单看工程收益，把 `audit_moved_primitives` 从「移动的子树」扩到「交给后代的东西变了的子树」，就能抓到 A；B 和 C 还需要核对重新提取才能得到的值。

### 8.5 核对办法

```bash
python3 research/geometry-dependencies/check_scene_reads.py --sites
```

从图元构建入口沿函数名展开，凡是按 id 查别的节点的函数都必须列在脚本里，否则非零退出。它只保证「查找被列出」，不判断重建规则对不对，上表的判定是人工做的。它不覆盖投影表、剔除索引等派生表，那部分只读了声明，没有逐项核对。

### 8.6 修复

三处都用同一个做法：某个读到的值变了，才重建读它的节点；重建只用保留的图元，不需要 Runtime 重新提取。

| | 怎么发现变了 | 重建什么 |
| --- | --- | --- |
| A | `turned_away` 记下每个隐藏背面的盒子上次朝哪边；`settle_inherited` 在投影表失效的增量里重新判断 | 朝向变了的盒子和它的子树；移进移出这类盒子的子树 |
| B | 图元记下文字盒被自身裁剪后剩下的部分（`own_viewport`），再与祖先裁剪求交，结果与现值比较 | 可视区变了的文字，以及它的行内图片的遮罩范围 |
| C | `TextOverChildren` 是父节点上被读到的全部内容，判断和比较用同一份 | 文字子节点；父节点画文字期间，子节点的图元先建好收着 |

8.2 表中这三行的「无」因此不再成立。

- 回归测试：`built_from_above.rs` 四个，`glyph_presentation.rs` 一个（`a_transition_spans_what_a_clip_above_the_text_leaves_of_it`）。撤掉修复后五个都失败。
- 代价：没有隐藏背面的盒子、也没有逐字呈现的文字时，A 和 B 只多两次判空。有的时候，每次投影表失效都要对每个这样的盒子或文字各查一次祖先链。C 让被父节点代画的文字多保留一份图元。
- 没有解决：3D 变换由动画驱动时，隐藏与否仍按样式里的变换判断，不按动画当前值。

### 8.7 第二层的单元

Scene 已纳入阶段 1，8.2 的读取归入下列单元。它们取自保留的节点记录 `SceneNodeMeta`（`meta.rs`），与第 2 节的单元不是同一层，写作 `Rec.X(n)`。

| 单元 | 记录里的字段 | 8.2 中谁读它 |
| --- | --- | --- |
| `Rec.Place(n)` | `layout`、`local_layout`、`layout_frame`、`scroll_offset`、`position`、粘性边、共享平移 `origin_run` | 页面原点、祖先裁剪与变换、图标对齐 |
| `Rec.Tree(n)` | `parent`、`children`，以及节点是否存在 | 全部 |
| `Rec.Published(n)` | `extracted_layout`：裁剪父级、粘性盒、滚动范围 | 祖先裁剪、粘性偏移 |
| `Rec.Transform(n)` | `transforms`、固定枢轴 | 祖先变换、背面 |
| `Rec.Clip(n)` | `overflow`、`clip_path`、圆角、模态框裁剪 | 祖先裁剪、逐字过渡的可视区 |
| `Rec.Opacity(n)` | 不透明度、可见性、是否成组 | 祖先不透明度 |
| `Rec.Text(n)` | 有没有文字、`text_hash`、字号、行高、居中 | 图标对齐、文字子节点 |
| `Rec.Role(n)` | 图标或 SVG、标题或文字宿主、是否自己放置文字、是否拆分子节点 | 图标遮盖、文字子节点、视觉父级 |
| `Rec.Hang(n)` | 视觉父级、浮层视觉父级、`z_index` | 视觉父级、层叠祖先 |
| `Rec.Content(n)` | 提取记录的其余内容，只在提取那一帧可用 | 节点自己的图元 |
| `Env` | 焦点环、阴影、圆角形状 | 图元几何 |
| `Motion` | compositor 的呈现与分组 | 是否成组；**背面不读它**，见 8.6 末条 |

- 派生量：祖先状态、朝向、可视区按读集展开；`turned_away` 和 `own_viewport` 属于「按派生值比较」。
- `Held`：重投影从保留的图元出发，所以图元自己的旧值也是输入，按 `Held_scene(n)` 处理。
- `Rec.Content(n)` 事后读不到。C2 不能在帧末重算它，只能核对版本；要比较结果，就得让 Runtime 重新提取。
- 归类以 8.2 的读取为准，是人工做的，没有逐字段的脚本核对。投影表等整表级产物不在内。

**衔接两层的义务。** `KEPT_RECORD_UNCHECKED` 的三个字段都会进入 Scene：

| 字段 | 允许怎样过期 | Scene 读它做什么 | 要论证的事 |
| --- | --- | --- | --- |
| `style` | 继承的不透明度；没有文字的盒子的语言 | 字号、行高、颜色、可见性，以及文字的语言 | 过期的只有那两项；不透明度取自 `source_style`，语言只在画文字时读 |
| `extracted_layout` | 失去布局结果的盒子保留旧结果 | 裁剪父级、粘性盒、滚动范围 | 这样的盒子不画任何东西，或者旧结果仍然正确 |
| `compositor` | 呈现期间随移动保留的行，绑定是旧的 | 呈现请求与绑定 | 移动不改变绑定的含义 |

**T5 的核对结果：不成立，反例在 `extracted_layout`。**

做法：在 9 个节点的文档上随机改样式、滚动、插入、移出和视口。每帧之后，用全部节点重新提取的记录另建一个场景，比较图元的次序、位置、变换、裁剪和不透明度；抽出的反例再与从零搭出的同一棵树比较。正常布局的帧跑了约 20 万（部分种子重复），另有约 1.2 万帧带动画。探针是临时的，没有提交。

| 字段 | 结论 | 依据 |
| --- | --- | --- |
| `style` | 未见反例 | 约 1 万帧里，把每条记录的继承不透明度、以及没有文字的节点的语言改成无关的值，画出来的完全相同；读取处也只有 `source_style` 的不透明度和画文字时的语言 |
| `compositor` | 画面未见反例，但注释写窄了 | 绑定过期很常见，动画刚开始时记录里就没有它，不限于「随移动保留的行」。画面、不透明度和 GPU 动画编号都一致，因为 Scene 按目标直接查呈现存储，已结束的绑定会跳过。唯一的差别是动画结束后可能多请求几帧呈现，600 ms 时已一致 |
| `extracted_layout` | **不成立** | 下面两个反例 |

反例一，**留下的记录是错的**，画面可见。滚动容器 40×25，带上下淡出边，里面有一个高 70 的行和一个空行：

1. 隐藏高的那行，内容不再溢出，淡出边消失；
2. 把另一行改到高 60，内容又溢出，底部应有 8 px 淡出，实际没有。

原因：`store_scroll_metrics` 写入新的滚动范围，但只在偏移被夹回时才标记；容器自己的布局结果几何相等，于是也不标记。临时让滚动范围变化时标记 `RENDER`，这个用例就正确了，随机测试里的滚动范围过期也归零。`KEPT_RECORD_UNCHECKED` 的注释只说到「失去布局结果」，滚动范围过期被它一并放过了。现已修复：标记移到 `store_scroll_metrics`，宿主设置和布局测得的滚动范围走同一处；无障碍的滚动范围原来也同样过期，一并修好。

反例二，**重新提取的记录才画错**。行内盒带裁剪，里面有绝对定位的盒子；其后代改尺寸后，绝对定位盒的布局结果被清掉，没有再算出来。保留的记录不裁剪它；此时只要改一下它的背景色，记录被重新提取，`clip_link` 落到父级那个高度为 0 的裁剪上，盒子消失。根源是 Runtime 丢了布局结果，这棵树从零布局的结果也与两者都不同，所以不能断言哪一边正确。

由此，T5 要改成带前提的命题：滚动范围必须单独成为单元并标记变化（标记已补上）；布局结果只在盒子不生成时才允许缺失。`style` 与 `compositor` 两条是测试证据加读代码，不是证明。

**顺带发现的问题。** 都不是豁免字段引起的。前四项在关掉调试断言的构建里同样发生：

| 现象 | 位置 | 触发 | 状态 |
| --- | --- | --- | --- |
| 一帧永远跑不完 | `layout_boxes.rs` `walked_layout_origin_in` | 隐藏的子树里留着旧的布局框架，换父级后框架互指成环 | 已修 |
| 越界崩溃 | `hit_test/index.rs` `remove`、`hit_test/bounds.rs` | 隐藏一个节点，同一帧把它的祖先换父级，之后再滚动它 | 已修 |
| 崩溃 `min > max` | `scene-ir/geometry.rs` `sticky_axis` | 粘性盒撑满包含块，两端的舍入差一个最低位 | 已修 |
| 绝对定位盒留在旧位置 | 提取的标记 | 盒子在行内盒里，更上层的祖先改为 `fixed`；Scene 停在旧处，Runtime 已算到新处 | 已修，见「行内盒的展开」 |
| 增量布局与从零布局不同 | Runtime 布局 | 块盒改为行内，旧尺寸留了下来 | 已修，见「行内盒的展开」 |
| 只在调试断言里失败 | `scene/delta.rs` `place_records`、投影表核对 | 隐藏盒下有粘性盒而祖先移动；粘性盒的祖先变为行内 | 未修 |
| 点中已隐藏或已移走的盒子 | `hit_test/patch.rs` | 盒子换到隐藏的父级下，旧位置的命中条目没撤 | 已修 |
| 点中的盒子与重建索引后不同 | `layout_results.rs` `publish_layout_results_anchored` | 盒子在原父级下重新插入，同一帧别处有滚动；或容器改为带裁剪的行内盒，同一帧子节点也变 | 已修 |
| 同上，余下的少数 | 未定位 | 见到的最小序列都带行内盒 | 未修，根因未查清 |

修好的几项里，除粘性盒是舍入问题、行内盒两项见下文外，都是同一种缺口：失效规则写在某个写入点上，另一条写入路径没有执行它。

- **布局框架。** 原来只有定位样式变化时才重算。现在换父级、摘下和停放都走 `reframe_boxes_left`，指向的盒子不再是祖先时重新测量。调试构建每次提交后核对「框架只指向祖先」。
- **命中索引。** 原来只有离开文档时才撤下旧条目。现在节点换了父级，重建时先撤掉它在旧位置的整个分支。调试构建核对每个条目都登记在它所指的父级下。
- **滚动范围。** 见反例一。

修后重跑随机测试约 7 万帧，没有再出现卡死、索引崩溃或 `min > max`。另外逐点比较保留的命中索引与重建的索引，修复没有引入新的差异；当时仍有约 2% 的随机序列结果不同。

- **布局结果的发布。** 那 2% 大多出自一处。结果被清掉后，若节点先作为祖先被顺带重新发布，新结果已经存下，却不标记命中条目；随后布局发布时两份结果相等，也不标记。现在没有旧结果可比的一律标记。2400 个随机序列（约 2.8 万帧）里还剩 5 个不同。

**行内盒的展开。** `display: inline` 的盒子里有块时，容器把它的子节点提到自己的流里，它自己不占位。这一步只搬了流内子节点，漏了其余的事：

- 直接放在里面的 `absolute`、`fixed` 盒子没人放置，从零布局也没有结果，不显示。反例二说的「从零布局与两者都不同」多半来自这里，没有拿原序列复核。
- 它自己的旧盒子、上下文和计划没有清掉。子节点以容器原点为准，再叠上它的旧位置，就偏了一次。
- 它的结果被清掉后没有再发布。
- 它重新得到上下文时，已有结果的子节点没有重新发布参与方式。`write_formatting_context` 原来认为没有上下文的节点，子节点都没有结果。

修后按产品入口 `layout_document_with_frontier` 比较增量与从零布局（盒子和完整结果）：同样 1200 个随机序列，不同的从 479 个降到 7 个；另一批从 437 个降到 17 个。剩下的在旧代码里也都不同。

**入口更正。** 上面各轮随机测试的增量一侧用的是 `layout_document`，即整页重排；产品帧不调用它。两条路径的差别：刚隐藏的盒子留着旧尺寸、并算进父级溢出范围，只在整页重排里大量出现。用产品入口重跑第一轮修复之前的代码，索引崩溃、`min > max` 和命中错误照样出现（约 4.2 万帧里命中错误 206 个序列，现在同样种子剩 6 个）；换父级后跑不完的那一项没有在这个入口上单独复核。

新发现、未修：

- 父级的溢出范围留着旧值；见下文「隐藏盒的溢出」，已修。
- 块从 `hidden` 变为显示时，没有重算行盒的 strut，只有测试里的断言会报出来。
- 展开的行内盒仍以 0×0 的空盒子裁剪内容、充当包含块。

**包含块换了。** 绝对定位盒挂在比容器更高的祖先上时，祖先变了，容器自己不一定重新布局，要靠容器的布局计划把盒子找出来重放。计划同时记着流内子节点和定位子节点，而流内有行内内容的容器、原生段落、有展开行内盒的容器不记计划，定位子节点也就跟着没有记录。祖先的 `position` 变化、移动或改尺寸后，这些盒子停在旧处。

修法是把两件事分开：流不可重放时，只要有挂在容器之外的定位子节点，仍留一份只含定位子节点的计划；读流的地方用 `flow_plan`，看不到它。四组各 1200 个随机序列（两组带没有 inset 的盒子），盒子位置或尺寸不同的从 4、8、4、6 个都降到 0。剩下的 23 个只差溢出范围，修前修后一样多或更少，不带行内盒时也有。

**隐藏盒的溢出。** 隐藏的盒子没有布局，只留一个 0×0 的空盒子；`position` 变化时它会换参照系，坐标随之离开原点。父级汇总 `overflow` 时把它也并了进去，而滚动范围的索引会跳过它。两处汇总现在都跳过不生成盒子的子节点。隐藏的 `fixed` 子节点从零布局时也会把页面原点并进来，所以这一项不只是增量问题。隐藏盒自己残留的坐标仍与从零布局不同，没有改。连页面坐标一起比较，产品入口 4800 个随机序列里不同的从 152 个降到 0，整页重排 1200 个里从 202 个降到 0。受影响的是公开的 `LayoutResult`；框架内只有粘性定位读它，没有找到画面出错的例子。

**重测，提交 `ec18405`，产品入口。** 3717 个序列、约 4.4 万帧：点错盒子 6 个，调试断言失败 19 个，保留的 Scene 与重新提取的 Scene 不同 15 个。看了其中三个最短序列，触发都相同：节点在原父级下重新插入，它下面绝对定位盒的布局结果被清掉，没有再发布。画面仍是对的（保留的记录不裁剪它），但记录一旦重新提取，它会被不是它包含块的裁剪容器裁掉。最短序列：4 挂到 1；5（纵向滚动，40×40）挂到 4；6（绝对定位，100×25）挂到 5；下一帧 5 再次挂到 4。所以「布局结果只在盒子不生成时才缺失」仍不成立，行内盒只是其中一条路径。未修。

死循环的最短序列，节点 1 是文档，其余初始未挂载，每行一帧：

1. 2 挂到 1；4（相对定位，裁剪，60×70）挂到 2；8（`display: none`，裁剪，40×25）挂到 3
2. 5 改为绝对定位的行内盒，顶 7，100×70
3. 3 改为绝对定位的行内盒，顶 7，100×25，挂到 4；5 挂到 8
4. 8 挂到 1；3 挂到 5
