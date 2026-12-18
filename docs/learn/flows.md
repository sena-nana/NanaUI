---
title: 端到端数据流
---

# 端到端数据流

按模块阅读能理解各层的职责；把四条跨层数据流连起来，才能看清它们为什么能组成同一个系统。下面每张图都从最外层输入开始，到应用回调或窗口像素结束。

## 流程一：状态变更如何变成像素

```mermaid
sequenceDiagram
  participant App as 应用
  participant Host as nana-ui 宿主调度
  participant Doc as RuntimeDocument
  participant Scene as UiScene
  participant GPU as 宿主 FrameContext
  App->>Host: UiMutation 入队，或 dispatch_program 宿主消息
  Host->>Host: RuntimeProgram::update 与 prepare_window_frame
  Host->>Doc: flush(viewport, text shaper)
  Doc->>Doc: 样式 → 文本测量 → 布局 → 命中与无障碍
  Doc->>Scene: apply_delta(ExtractedNode, removals)
  Host->>GPU: 获取 Surface，录制资源生产与 SceneWgpuPainter
  GPU->>GPU: 单次 submit 后 present
  Host->>App: window_frame_presented，回收旧资源
```

关键点：

- **一次提交，一棵树。** `MutationQueue` 在帧边界整批校验并原子提交；不会发布半棵树。
- **无变更不空转。** 静态窗口保持 `FrameDemand::OnDemand`。合成器动画与外部纹理更新只唤醒需要的窗口。
- **失败回滚整帧。** `FrameContext` 独占编码、提交与丢弃；绘制失败时不留下半帧资源状态。
- **释放发生在呈现之后。** 被替换的纹理和帧租赁要等 `window_frame_presented` 才能复用。
- **遮挡窗口不伪造上屏。** 最小化或零尺寸窗口仍可运行应用准备逻辑，但跳过 UI `flush`、Surface 获取和 `present`。

## 流程二：点击如何变成应用回调

```mermaid
sequenceDiagram
  participant OS as 原生窗口
  participant Input as nana-ui-input
  participant Ctx as Runtime AppContext
  participant World as UiWorld
  participant App as 应用回调
  OS->>Input: 平台窗口事件
  Input->>Input: 降维为 CanonicalInputEvent，分配序列与时间戳
  Input->>Ctx: route_input(event)
  Ctx->>World: 查询增量命中索引、焦点链与浮层规则
  Ctx->>App: 派发 Activate / Change / Drag 等类型化事件
  App->>World: 写信号或提交 UiMutation
```

无头测试与 DevTools 使用同一套规范事件和 `route_input`。平台差异停在宿主边界，路由规则不会在测试窗口与生产窗口之间分叉。

## 流程三：文字如何变成屏幕像素

```mermaid
flowchart TB
  Source["文本与 TextStyle"] --> Engine["nana-text::TextEngine"]
  Engine --> Font["字体匹配与回退"]
  Font --> Shape["字素簇 / BiDi / OpenType 整形"]
  Shape --> Layout["UAX #14 折行、对齐、截断"]
  Layout --> Store["TextLayoutStore<br/>代际句柄保留在节点上"]
  Store --> Extract["Runtime 抽取 ExtractedNode"]
  Extract --> Scene["UiScene 文本图元"]
  Scene --> Atlas["SceneWgpuPainter<br/>字形栅格与图集"]
  Atlas --> Surface["当前宿主帧"]
```

宽度或换行约束变化只重跑行布局；文字颜色、透明度和几何变换不触碰文本引擎。可变字体轴动画会重新整形，绝不拿几何缩放代替真实字形。

## 流程四：GPU 画面如何进入保留树

```mermaid
flowchart TD
  Producer["应用或独立 GPU 生产者"] --> Texture["GpuTexture / FrameLease"]
  Texture --> Slot["HostTextureRegistry 槽位<br/>字符串名是稳定身份"]
  Slot --> View["GpuTextureView<br/>树上的普通节点"]
  View --> World["UiWorld：布局、裁剪、命中、文档顺序"]
  World --> Extract["flush 抽取 CustomRenderNode"]
  Extract --> Scene["UiScene / FramePlan"]
  Slot --> Painter["SceneWgpuPainter 每帧解析槽位"]
  Scene --> Painter
  Painter --> Target["当前目标 pass 中按文档顺序采样"]
```

默认路径是“各生产者渲染到纹理，树只挂一个 `GpuTextureView`”，因此换帧不需要重建节点。只有在完全不想要中间纹理、必须把命令直接录进当前 UI 通道时，才使用 `GpuView` 和显式注册的 `SceneGpuRenderer`。

## 四条流的共同结构

| 阶段 | 所在层 | 统一动作 |
| --- | --- | --- |
| 外部输入 | 应用、系统、GPU 生产者 | 产生业务事件、文本、字体、纹理或帧 |
| 边界降维 | 输入、文本、CSS、GPU 合同 | 翻译成框架可验证的类型 |
| 权威汇合 | `nana-ui-runtime` | 写入 `UiWorld` 或当场读取逻辑状态 |
| 场景投影 | `nana-ui-scene` | 增量生成纯数据 `UiScene` 和 `FramePlan` |
| 帧内呈现 | `nana-ui` / 宿主 | 在宿主的设备与帧里录制、提交、呈现 |

一句话判断边界：**输入在边界降维，状态由 `UiWorld` 持有，绘制由 `UiScene` 描述，设备与提交归宿主。**

## 继续阅读

- [保留树：UiWorld](/learn/runtime-tree) · [Scene 提取](/learn/scene-extraction)
- [GPU 与帧生命周期](/learn/gpu-frame)
- [框架如何运行](/reference/how-it-works) · [一帧的生命周期](/architecture/frame)
