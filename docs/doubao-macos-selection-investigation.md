# 豆包 macOS 全局划词调研

2026 年 12 月 4 日 · 豆包桌面版 2.38.20 · Apple Silicon

豆包先通过 macOS 辅助功能（AX）读取选区，AX 无结果时才根据应用和配置回退到模拟复制。本机样本中，Discord 和 Chrome 通过 AX 取词，微信的成功样本走模拟复制。VoxBridge 可以据此分别优化 Electron 的首次 AX 读取和微信的取词覆盖。

## 豆包的取词流程

1. **识别手势。** 原生监听支持拖选、多击和 Shift 点击。普通拖选分支比较鼠标起止位置的距离，阈值约为 5 个坐标单位。窗口位置改变可以取消取词。日志记录了 124 次拖选触发、47 次多击触发和 54 次窗口变化取消。Shift 点击由二进制分支确认。
2. **读取 AX 选区。** 识别密码框后停止取词。标准选区使用 `AXSelectedText`、`AXSelectedTextRange` 和 `AXBoundsForRange`。网页文档可以通过 `AXSelectedTextMarkerRange` 获取范围，再用 `AXStringForTextMarkerRange` 和 `AXBoundsForTextMarkerRange` 读文字和位置。代码会检查选区矩形是否有效、是否离鼠标过远。
3. **按条件回退到复制。** AX 返回后，代码按应用、AX 结果和配置判断能否回退。二进制里有应用和站点屏蔽规则、复制菜单禁用规则，以及为部分场景尝试菜单「复制」动作的分支。日志也记录了复制被禁止的情况。
4. **读取并恢复剪贴板。** 复制路径备份剪贴板条目，触发复制后以剪贴板变更计数为依据限时等待，再读取文本。二进制显式调用 CoreGraphics 发送带 Command 修饰键的 C 键事件。若等待期间检测到用户另行复制，恢复分支会跳过写回。备份逻辑有格式例外，例如会跳过 `com.microsoft.ole.source.*`。

## 本机运行日志

统计取自 `~/Library/Application Support/Doubao/sdk_storage/log/saman_2026.1204.0.log`。仅提取划词事件、应用标识和耗时。以同一进程和线程上最近的取词入口关联后续结果，用服务层返回选区的记录确认成功。

| 应用 | AX 取词尝试 | AX 返回选区 | 模拟复制返回选区 | 复制超时 |
| --- | ---: | ---: | ---: | ---: |
| Discord | 6 | 6 | 0 | 0 |
| Chrome | 3 | 3 | 0 | 0 |
| 微信 | 37 | 0 | 28 | 7 |

微信另有 2 次失败，其中日志记录了复制禁用。全应用样本共记录 88 次 AX 取词尝试和 33 次 AX 成功。34 条 `Run GetSelectedTextBySimulatedKey cost:` 耗时记录的中位数为 28.16 ms，范围为 26.81–60.25 ms。8 条剪贴板无变化超时记录的范围为 100.34–204.68 ms。耗时口径为复制阶段，样本来自同一台机器的日常使用，各应用样本量有限。

## VoxBridge 现状

- 当前划词预览实现已监听拖选和多击，鼠标抬起后固定等待 75 ms，再到后台线程读取 AX。选区请求随鼠标动作、应用切换和工作空间切换失效，回到主线程后会复核前台进程和请求代次。 [手势与读取调度](../src-tauri/src/selection_translation/macos.rs#L252)
- 读取器已有标准 AX 选区、Text Marker、密码框过滤、鼠标命中与选区边界校验。首次 AX 无结果时，才尝试为支持的 Electron 应用启用 `AXManualAccessibility`，按应用进程记住启用时间，必要时等约 2.2 秒再读一次。AX 仍无结果就结束取词。 [AX 读取器](../src-tauri/src/selection_translation/accessibility.rs#L184)
- 浮层优先使用选区边界定位，缺少有效边界时用鼠标位置。用户点「翻译」后才向翻译服务提交选区。剪贴板监听是独立入口，可进一步开启自动翻译。 [浮层定位](../src-tauri/src/selection_translation/panel.rs#L344) · [翻译发起](../src-tauri/src/selection_translation/macos.rs#L388) · [剪贴板监听](../src/hooks/useTextTools.ts#L36)

## 优化顺序与验收

1. **先减少 Discord 首次划词等待。** 在已知且支持的 Electron 应用切到前台时尝试准备 AX 树，按进程及启动时间去重。用同一段测试文本分别测重启后的首次划词和连续划词，记录鼠标抬起至浮层出现的耗时。覆盖首读失败后重试、快速切换前台和连续更换选区，确认浮层只展示当前选区。
2. **给微信验证按应用启用的复制回退。** 只在有效选区手势、前台应用仍匹配且 AX 无结果时尝试。覆盖复制菜单禁用、敏感输入框、空选区、超时和用户同时手动复制。用纯文本和含图片或富文本的剪贴板条目验证恢复，并在同时开启剪贴板监听及自动翻译的情况下，确认临时取词只驱动当前划词浮层。
3. **降低误触发。** 将拖选距离和修饰键手势作为单独的交互改动验证。用小幅抖动、短词拖选、多击、Shift 点击、拖窗口、滚动和多显示器边缘的场景，检查取词和取消是否符合预期。约 5 个坐标单位是豆包这个版本的观察值，VoxBridge 的阈值按实测选择。

## 二进制证据

桌面应用的 Bundle ID 为 `com.bot.pc.doubao`。全局取词入口位于随附的 Chromium 原生框架。分析对象为以下安装包内文件。

```text
/Applications/Doubao.app/Contents/Helpers/Doubao Browser.app/Contents/Frameworks/Doubao Browser Framework.framework/Versions/147.0.7727.149/Doubao Browser Framework
SHA-256  313b11570d479003689bce8c182f93a42acbdf9aad16353b1fd3cd809b58fae5
```

REA Mach-O 证据 ID 为 `ev_a2ca4450e6064178cda5c16ee898d15ca51fae039ed164a55ee259268878e586`。以下是该 ARM64 切片的静态虚拟地址，可用 `xcrun llvm-objdump -d` 指定起止地址复核。

| 地址 | 观测 |
| --- | --- |
| `0x8ed4cc8` | 引用开始通过 AX 获取用户选区的日志 |
| `0x8ed8a78` | 处理 AX 结果并判断是否允许复制回退 |
| `0x8ed8ea0` | 调入复制回退入口 `0x8ed2d38` |
| `0x8ed0f74` | 创建并发送 Command+C 键事件 |
| `0x8ed276c` | 引用等待复制后剪贴板取词的日志 |
| `0x8ed21d0` | 引用检测到用户复制后跳过恢复的日志 |
| `0x8ee042c` | 引用窗口位置变化时取消取词的日志 |
| `0x8ee05b0` | 计算鼠标位移并与约 5 个坐标单位比较 |
| `0x8ee091c` 和 `0x8ee0ab0` | 分别引用 Shift 点击和多击触发日志 |

应用名单与开关取值会影响复制回退。二进制分支和既有日志用于确定实现与已观察行为，首次划词的端到端耗时和剪贴板恢复完整性留给受控复测。
