# 前端组件复核记录

2026 年 12 月 10 日，工作树基线 `dc4552c`。源文件、已生成路由及正式路由目录均纳入静态检查。以下为迁移前的证据，文件和行号定位重构前的实现。复核结果见[实施验收记录](README.md#实施验收记录)。

## 手写卡片

| 实现和证据 | 重复的规则 | 迁移判断 |
| --- | --- | --- |
| [返利概览](../../web/src/features/user-referrals/index.tsx#L66)、[个人首页](../../web/src/features/user-dashboard/overview-cards.tsx#L23)、[个人用量](../../web/src/features/user-usage/summary-cards.tsx#L54) | 四张返利卡重新实现了标题、主值、换行和内边距。首页和用量已有共同实现。 | 返利直接用 `MetricCard`，继续传入骨架和已有测试标识。返利率、冻结时间和按钮留在返利页面。 |
| [管理用量](../../web/src/features/usage/usage-summary-cards.tsx#L101)、[监控请求](../../web/src/features/monitoring/components/request-overview.tsx#L120)、[系统状态](../../web/src/features/monitoring/components/system-status.tsx#L190) | 三处手写指标卡，重复使用 `bg-card`、圆角、边框、阴影、悬停位移、图标缩放和入场。三处标签、数字、补充内容的布局已有差异。 | 统一基础表面、标签、主值和装饰图标。让各特性保留延迟分位、进度、请求详情及其按钮。统计正文统一为描述列表结构，真实操作单独可聚焦。 |
| [用量洞察](../../web/src/features/usage/usage-insights-grid.tsx#L587) 的四个图表面板 | 高度、边框、内边距、过渡及边框悬停重复。 | 在用量功能内部共享面板外壳。图表实例、图例和无障碍数据留在各图表。 |
| [管理首页](../../web/src/features/dashboard/index.tsx#L184)、[首页运行面板](../../web/src/features/dashboard/components/operations.tsx#L21) | 两处维护接近的暗色阴影、悬停和表面。 | 基础 `Card` 和语义色统一。图表、排行、活动面板由首页组合。 |
| [支付概览](../../web/src/features/orders/overview.tsx#L129)、[账号总览](../../web/src/features/accounts/index.tsx#L575)、[安全审计](../../web/src/features/security-audit/index.tsx#L73) | 存在标题、主值和补充描述的手写实现。账号概览另有详情入口。 | 用第一批迁移后的 API 检查是否能直接复用。具有不同交互契约的卡以 `Card` 槽位组合。 |
| [订阅套餐](../../web/src/features/user-recharge/plan-list.tsx)、[渠道状态](../../web/src/features/channel-status/status-card.tsx) | 复用基础卡片表面。套餐含销售动作，渠道含健康记录与状态。 | 各自保留完整业务结构。核查表面与状态令牌，避免加入指标卡变体。 |

## 其他控件

| 控件 | 当前证据 | 合并边界 |
| --- | --- | --- |
| 数据表 | [Frame](../../web/src/components/data-table/frame.tsx#L62) 已把配置好的表模型与内部表模型分开，并共用 [DataTableRows](../../web/src/components/data-table/rows.tsx) 和 [TableViewport](../../web/src/components/data-table/viewport.tsx)。13 个业务 TSX 文件仍直接使用 `flexRender`。 | 代理、系统日志、公告及备份的普通行优先复用渲染器。计价同步、审计选择、抽奖赢家等逐一核对可编辑行、选择和空态，再决定共用程度。跨表复用渲染与无障碍语义，业务持有数据、筛选和操作。 |
| 详情弹窗 | [订单](../../web/src/features/user-orders/index.tsx#L293) 与 [订阅](../../web/src/features/user-subscriptions/details.tsx#L47) 各自实现限高、头尾边框、滚动正文、退出动画中保留记录及关闭还焦。 | 共用现有 Dialog 上的滚动壳。页面提供标题、内容、动作和还焦目标。记录删除后还焦到当前列表入口。 |
| 字段 | [FieldLayout](../../web/src/components/field-layout.tsx#L24) 已有可见错误。[订阅 Field](../../web/src/features/subscriptions/fields.tsx#L35) 另写标签和说明关联，错误只对读屏可见。 | 即用现有字段约定，保留业务后缀、输入格式与校验。支付已使用 `FieldLayout` 的字段不用重写。 |
| 保存与放弃 | 通用、功能、页面、邮件、网关和安全认证均已使用 [MobileSettingsActions](../../web/src/components/settings-actions.tsx)。功能、页面、邮件共用 [SettingsDiscardDialog](../../web/src/components/settings-discard-dialog.tsx)，后者接收两个固定翻译命名空间。 | 复用已存在的移动保存栏和简单放弃流程。给放弃弹窗传已翻译文案。网关的修订冲突、敏感写入验证和局部提交由各自业务控制。 |
| 页签 | [tabs-05](../../web/src/components/shadcn-space/tabs/tabs-05.tsx) 内共享下划线轨道，同时提供链接导航与页内切换。[条款](../../web/src/features/legal/topbar.tsx#L61) 和 [手机设置](../../web/src/features/settings/index.tsx#L62) 都用链接版本。`tabs-06` 使用页内版本，另有竖排设置布局。 | `tabs-05` 继续唯一拥有下划线和横向可见定位。文档章节滚动由读者页面拥有，设置的后退与当前路由由链接驱动。 |
| 加载与错误 | 已有 [QueryState](../../web/src/components/query-state.tsx)，用量、充值、安全审计、订单等已使用。帮助中心目录仍自行排版错误和重试。 | 复用状态呈现。加载方式、能否显示旧数据、字段错误和敏感操作提示由功能决定。 |

## 删除和保留清单

| 处置 | 项目与核对结果 |
| --- | --- |
| 删除完整声明及导出 | `CardAction`、`CardFooter`、`TableCaption`、`TableFooter`、`SidebarFooter`、`SidebarMenuBadge`、`SidebarMenuSkeleton`、`CommandShortcut`、`ButtonGroupText`、`ButtonGroupSeparator`、`AlertTitle` 均仅有本文件声明与导出。删除 `CardAction` 时清除 [CardHeader 的选择器](../../web/src/components/ui/card.tsx#L22)。 |
| 收回导出 | `ScrollBar`、`DialogOverlay`、`SelectScrollUpButton`、`SelectScrollDownButton` 均有文件内调用。用两条入口和全仓检索复核其余符号，逐项清理。 |
| 删除无读者的属性及分支 | [兑换历史](../../web/src/features/user-redeem/index.tsx#L58) 的 `days` 原先恒为 `null`。[请求监控](../../web/src/features/monitoring/components/request-overview.tsx#L68) 原先三处写入 `progress: null`。[客户账户内容区](../../web/src/components/layout/content-section.tsx) 原先的 `compactInset` 无调用方传值。 |
| 删除闲置资源 | 登录目录下 `dashboard-dark.png`、`dashboard-light.png` 合计 912,753 字节。应用、测试与 PDF 入口静态检索均无引用。 |
| 移到测试支持后收回入口 | [会话 Store](../../web/src/stores/identity-session.ts#L79) 的 `setSession` 当前仅由测试使用。夹具应建立完整的期望会话状态。更新旧测试后再删除运行时的测试便利入口。 |
| 保留已确认入口 | [独立 PDF 入口](../../web/tools/legal-pdf-renderer.tsx#L10) 通过 `?inline` 导入 `legal-print.css`，管理预览、公开阅读和 PDF 都使用 `LegalArticle`。保留全局类型声明、`tabs-06`、`ButtonGroup` 和测试夹具。 |
| 清理构建上下文 | 审查时记录了 1,009 个已跟踪的 `web/output/` 文件，在后续清理中移除并加入 [Docker ignore](../../deploy/Dockerfile.dockerignore)。另有 3 个已跟踪的 `web/.tanstack/tmp/` 生成文件，后续确认构建是否需要。 |

此前远端 Knip 去掉 UI 通配忽略后报告 15 个文件中 35 个无外部消费者的导出。本表列出的符号已经按当前工作树重新反查。其余候选要在干净目录用有效路由表重跑 Knip，再区分文件内调用、测试入口和真正的闲置代码。

## 业务覆盖记录

| 区域 | 核对的目录 | 关注点 |
| --- | --- | --- |
| 公开与认证 | `auth`、`errors`、`legal` | 登录／注册共用表单壳、OAuth 与同意策略，错误路由的角色跳转，条款当前与历史路由、目录、焦点和独立渲染入口。 |
| 普通用户 | `api-keys`、`settings`、`user-dashboard`、`user-orders`、`user-recharge`、`user-redeem`、`user-referrals`、`user-subscriptions`、`user-usage` | 同组缓存、指标、桌面与手机展示、表单字段、分页、时区、报价、订单及返利数据链。 |
| 跨角色 | `announcements`、`channel-status`、`help-center`、`lottery` | 公告在应用壳挂载的位置、渠道卡用途、客户目录与 API Key 的数据归属、抽奖项和历史查询。 |
| 管理目录与交易 | `accounts`、`groups`、`proxies`、`users`、`orders`、`subscriptions`、`redemption-codes`、`referrals` | 列定义、渲染、移动端摘要、查询与命令、权限、版本、批量操作和打开／关闭焦点。 |
| 管理观测与设置 | `channels`、`dashboard`、`data-backup`、`feature-settings`、`gateway-settings`、`general-settings`、`legal-settings`、`mail-settings`、`monitoring`、`page-settings`、`payment-settings`、`security-audit`、`security-authentication`、`usage` | 旧路由目标、指标、图表、工作进程、备份状态、支付和安全配置、草稿、修订、控件复用与应用壳依赖。 |

覆盖包括文件、入口和引用扫描，表中具体发现经源码反查。逐页浏览器场景以已执行记录和设计中的验收矩阵为准。
