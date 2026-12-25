# DockedCallout

停在安全区某个角上的引导卡，加上跟着目标走的信标环。和挂在锚点旁、跟着锚点移动的 `AnchoredCallout` 不同，停靠卡在一个步骤里守住同一个角：目标移动、面板开合都不会让卡片跳动，跟着目标走的只有信标。

`DockedCallout` 是无头的策略：选哪个角、什么时候换角、什么时候缩成胶囊、遮罩什么时候不再出现、换步时卡片和信标从哪里滑过来。卡片的内容、节点、步骤与前进条件、每一步偏好哪个角、禁区从哪里来，以及滑动用的动效，都由应用提供。

## 工作逻辑

浮层的定位、层叠、关闭和焦点归还统一走 OverlayHost；应用只持有打开状态与业务内容。

```mermaid
flowchart LR
  App["应用 open 状态"] --> Widget["DockedCallout"]
  Widget --> Host["OverlayHost"]
  Trigger["触发器 / 关闭请求"] --> Widget
  Host --> Focus["模态栈与焦点归还"]
  Host --> Scene["UiScene 文档顺序"]
  Widget -->|"选择 / 关闭 / 动作"| App
```

## 选角

```rust
use nana_ui::runtime::{CornerDock, DockCorner, LayoutBox};

let dock = CornerDock::new(safe_area); // 默认留 DOCK_CLEARANCE = 8 px
let pick = dock.pick(card_size, capsule_size, &[DockCorner::TopRight], &keep_clear);
// pick.corner：卡片停的角；pick.squeezed：没有哪个角放得下整张卡
```

`CornerDock::pick` 按偏好顺序、再按 `DockCorner::ALL` 找第一个整张卡与每个禁区都隔开 `clearance` 的角；没有就找胶囊放得下的角；还没有就把胶囊放在第一个偏好角。卡片按所在角自己的两条边锚定，所以高度变化只向舞台内侧生长，角不动。

禁区（keep-clear）是卡片不能压住的矩形：步骤指着的东西、已经打开的面板、这一步将要打开面板的位置。

## 一个步骤里

```rust
use nana_ui::runtime::{DockedCallout, DockedCalloutStep};

let mut callout = DockedCallout::new();

let frame = callout.update(DockedCalloutStep {
    step: step_key,           // 步骤键变了才重新选角
    dock: CornerDock::new(safe_area),
    card: [328.0, measured_card_height],
    capsule: [328.0, 46.0],
    preferred: &[DockCorner::TopRight, DockCorner::BottomLeft],
    keep_clear: &keep_clear,
    panel_open,               // 这一步的面板已经打开
    scrim: true,              // 这一步要不要在信标周围加遮罩
    may_give_way: true,       // 分段过渡卡传 false
});
```

`DockedCalloutFrame` 给出这一帧的结果：

| 字段 | 含义 |
| --- | --- |
| `corner` | 卡片停的角 |
| `compact` | 以胶囊显示 |
| `can_collapse` | 卡片本该让位、但用户把它展开了：提供收起 |
| `scrim` | 显示信标周围的遮罩 |
| `new_step` | 步骤键和上一帧不同 |
| `slide` | 卡片要滑到它的角（新步骤，或被迫换角）；只改窗口大小时原地重新锚定，不滑 |

规则：

- **锁角。** 同一个步骤键、同一块安全区里角不变；只有胶囊在当前角也会压住禁区时才换到另一个放得下胶囊的角。安全区变化（改窗口大小）会重新选角，但不滑动。
- **让位。** 这一步的面板打开了，或者当前角放不下整张卡时，卡片以胶囊让位（`may_give_way` 为 `false` 时从不让位）。
- **切换。** `toggle()` 在整卡和胶囊之间切换；换步或让位的原因变化时，切换被丢弃。
- **遮罩只出现到面板打开为止。** 一旦这一步报告过 `panel_open`，这一步里遮罩就不再盖回来；换步后重新按 `scrim` 显示。

步骤显示的不是停靠卡（比如居中的对话框）时调用 `undocked(step, panel_open)`，让步骤键和遮罩状态照常推进。隐藏引导时调用 `reset()`。

## 换步时滑动（FLIP）

卡片在新位置布局之前量不到新框，所以滑动分两帧：

```rust
use nana_ui::runtime::{BeaconSlide, CardSlide};

// 这一帧：卡片刚被挪到新角。记下它原来画在哪（First），并让它先保持不可见。
if frame.slide {
    callout.begin_card_slide(old_box, now); // 之前没显示时传 None
}

// 之后每一帧开头：布局给出新框（Last）后取出反转偏移（Invert），交给自己的动效播放（Play）。
match callout.take_card_slide(now, || laid_out_card_box) {
    Some(CardSlide::From { dx, dy }) => { /* 从 (dx, dy) 平移回原位 */ }
    Some(CardSlide::Settle) => { /* 原地轻微落定 */ }
    Some(CardSlide::Enter) => { /* 之前没显示：进场 */ }
    Some(CardSlide::Lost) => { /* 已经没有布局框：清掉动效 */ }
    None => {} // 没有待滑动，或布局还没跑
}

// 信标：每次摆放都报告位置；只有新步骤时才返回滑动。
for (ring, slide) in rings.iter().zip(callout.place_beacons(beacon_rects, frame.new_step)) {
    match slide {
        Some(BeaconSlide::From { dx, dy }) => { /* 从上一步同序号信标的位置滑过来 */ }
        Some(BeaconSlide::Appear) => { /* 上一步没有：出现 */ }
        None => {}
    }
}
```

偏移小于半个逻辑像素算作原地。`take_card_slide` 在 `begin_card_slide` 的同一动画时刻不会返回，保证读到的是新布局。

## 和其他引导部件

- 信标周围的遮罩用 `SpotlightScrim` 或应用自己的画法，孔就是信标矩形。
- 卡片的外形可以用 `CalloutPlatePainter`（`CalloutSide::None` 时没有指针）。
- 需要贴着目标、跟着目标移动的提示用 `AnchoredCallout`。

## API

| 名称 | 说明 |
| --- | --- |
| `DockCorner` | 四个角；`ALL`、`is_right()`、`is_bottom()` |
| `CornerDock::new(area)` / `.clearance(px)` | 停靠区与留白 |
| `CornerDock::rect` / `crowds` / `free_corner` / `pick` / `must_move` | 纯几何：角上的框、是否压住、选角、是否必须换角 |
| `DockedCallout::update(DockedCalloutStep)` | 推进一帧，返回 `DockedCalloutFrame` |
| `DockedCallout::undocked(step, panel_open)` | 这一帧不显示停靠卡 |
| `DockedCallout::toggle()` | 整卡与胶囊互换 |
| `DockedCallout::begin_card_slide` / `take_card_slide` / `card_slide_pending` | 卡片 FLIP |
| `DockedCallout::place_beacons` | 记录信标位置，新步骤时返回 `BeaconSlide` |
| `DockedCallout::reset()` | 隐藏后全部忘掉 |
