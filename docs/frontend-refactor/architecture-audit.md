# 前端架构复核记录

2026 年 12 月 10 日，工作树基线 `dc4552c`。以下记录重构前的架构状态，覆盖应用入口、68 个路由模块、API 与传输、共享 hooks、会话、主题和语言、PDF 入口、Vite 与 CI 配置、41 个 Playwright 规格文件。源目录共 541 个文件、38 个业务目录。重构后的复核见[实施验收记录](README.md#实施验收记录)。

## 构建与运行基线

**P2 · 构建的类型检查可能先读到过期的路由表。** 当前 Git 跟踪的 [routeTree.gen.ts](../../web/src/routeTree.gen.ts#L14) 还把 `/legal/$slug` 作为单独页面，缺少 [条款父路由](../../web/src/routes/legal/route.tsx)、条款索引、历史版本和 [条款后台](../../web/src/routes/_authenticated/legal-settings.tsx)。[pnpm build](../../web/package.json#L9) 先运行 `tsc -b`，生成器在 [Vite 配置](../../web/vite.config.ts#L28) 中运行。源码足以确认路由表漂移和执行次序。当前状态下干净构建的实际报错仍需远端验证。提交生成产物并保证生成在类型检查之前完成。干净目录执行完整 CI 构建后，用 Git 检查路由表漂移。

**P3 · 浏览器用例尚有四条依赖已经变化的实现。** [账户页](../../tests/e2e/user-account-pages-preview.spec.ts#L147)、[订阅](../../tests/e2e/user-subscriptions-preview.spec.ts#L80)、[工作区布局](../../tests/e2e/user-workspace-layout.spec.ts#L22) 还匹配 `Settings · …` 按钮和旧菜单。[后台仪表盘](../../tests/e2e/admin-preview.spec.ts#L61) 则拦截 Vite 开发环境的 TypeScript URL。改成按导航容器、链接和 `aria-current` 验证。图表容错以可从生产构建访问的脚本边界或浏览器置入的真实图表失败条件测试。

## 数据与写入正确性

| 优先级 | 当前证据 | 影响与验证状态 |
| --- | --- | --- |
| P2 | [平台客户端](../../web/src/api/platform-client.ts#L37) 把发送写请求阶段中的非 API 错误包装为请求前错误，[保存处理](../../web/src/features/gateway-settings/index.tsx#L257) 因而仍允许提交。 | 请求可能已完成写入，浏览器只丢失响应。此前隔离 Chromium 已见到断线后自动恢复可保存状态。另有 [表单 DOM 观察](../../web/src/features/gateway-settings/index.tsx#L116)，由子节点属性间接确定有效性。计划使用业务草稿数据确定有效性。 |
| P2 | [充值创建](../../web/src/features/user-recharge/balance-form.tsx#L119) 的幂等键保存在组件 ref，收到响应后才持久化订单 ID。[数据库](../../src/crates/store/src/postgres/application_settings/payments.rs#L170) 使用用户与幂等键查重。 | 收到响应之前刷新会丢失原购买意图，再次发起会用新键。这是静态确认的重复建单风险，生产支付结果尚未实测。先用隔离支付夹具覆盖提交后断线再刷新。 |
| P2 | [API Key 列](../../web/src/features/api-keys/index.tsx#L186) 可排序，[Frame](../../web/src/components/data-table/frame.tsx#L100) 在仅传 `manualPagination` 时仍执行本地排序。[后端](../../src/crates/store/src/postgres/model_keys/lifecycle.rs#L22) 固定按 ID 翻页。 | 50 条以上只有当页内顺序变化。页码、过滤和排序必须和返回页的契约一致。保留 ID 游标期间关闭排序入口。 |
| P2 | [API Key 列表](../../web/src/features/api-keys/index.tsx#L147) 按站点时区格式化，列文案写 UTC。[编辑器](../../web/src/features/api-keys/editor.tsx#L70) 的到期输入使用 UTC。订阅与记录共用格式的其他入口见 [订阅格式](../../web/src/features/user-subscriptions/format.ts#L7)、[记录格式](../../web/src/hooks/use-record-format.ts#L8)。 | 先前隔离 Chromium 在上海时区复现 08:00Z 被显示为 16:00 且标为 UTC。日期标签和格式应读取同一份时区设置。 |
| P2 | 普通用户订单支持失败、过期筛选。[SQL 列表](../../src/crates/store/src/postgres/engagement/commerce_orders.sql#L4) 和 [筛选基表](../../src/crates/store/src/postgres/engagement/commerce_pages.rs#L61) 都把失败、过期和已到期的待支付订单投影成取消。 | 所选筛选筛不到对应数据，还会看到错误的状态标签。支付订单详情已经有待支付到期映射，可将列表和筛选使用的有效状态作为单一语义。 |
| P2 | [返利历史](../../web/src/features/user-referrals/records.tsx#L22) 与 原个人资料邀请码组件（`profile-invitation.tsx`，现已移除） 读同一份完整结果。[查询](../../src/crates/store/src/postgres/engagement.rs#L193) 每类封顶 500 条，并为客户组装界面用不到的受邀人邮箱。 | 501 条以上无法查询旧数据，轻量读入口也需轮询重数据。按用户权限划定客户记录字段，后台保留业务需要的查询维度。 |
| P3 | [API Key 分组](../../web/src/features/api-keys/index.tsx#L85) 和 [帮助中心目录](../../web/src/features/help-center/customer-catalog.tsx#L15) 调用同一函数，各有缓存键。[分组保存](../../web/src/features/groups/index.tsx#L153) 只失效其中一个。 | 同一会话内可出现不同结果。跨浏览器或跨身份变更仍须靠客户端重新读取服务端，单靠 Query 失效无法跨浏览器传播。 |
| P3 | [分组查询](../../web/src/features/groups/index.tsx#L118) 保留上一页并允许旧行菜单操作。[商务占位](../../web/src/hooks/use-commerce-page.ts#L79) 按会话和 scope 判断，[订阅的当前／历史](../../web/src/features/user-subscriptions/index.tsx#L81) 仍会筛选旧页。 | 同条件换页与切换筛选需要各自反馈。两视图间可短暂出现空列表，旧行操作也可能指向用户当前不可见的记录。 |

## 模块边界

**表格接收的错误缺少发生阶段。** [表格布局](../../web/src/components/data-table/frame.tsx#L178) 优先渲染错误体，即使有已加载的同查询结果。重构时让初次或切页失败阻断对应结果，同一查询刷新失败时保留行、视口和焦点，由调用方按操作对新修订的要求决定何时重启提交。

**应用壳和通用部件之间存在循环。** [SearchProvider](../../web/src/context/search-provider.tsx#L2) 导入并渲染 `CommandMenu`，[CommandMenu](../../web/src/components/command-menu.tsx#L5) 又导入该 Provider 的 hook。由登录后的应用壳将 CommandMenu 作为 Provider 子节点组合即可破环。顶栏直接挂公告、个人菜单从设置目录取头像、用户侧栏从设置页取导航，均表明这些调用方属于应用壳。通用头部、头像展示及可用入口定义迁到明确的共用所有者。数据库恢复的全局协调状态也应由路由组装和恢复页面共享，登录工具无需依赖备份页面内部实现。

**同一业务的请求职责横跨全局 hook 与页面。** [useCommercePage](../../web/src/hooks/use-commerce-page.ts#L32) 在一起管理查询键、URL 参数、分页、排序、轮询、占位、错误 Toast 和导出，返回类型还耦合 TanStack Table 的状态形状。订单、计划、订阅的只读操作可使用按资源定义的查询。有导出需求的页面直接调用该领域导出函数。现有 [商务命令](../../web/src/hooks/use-commerce.ts#L23) 的事件名可约束，事件参数仍是自由键值对象。[参与功能 hook](../../web/src/hooks/use-engagement.ts#L114) 同时暴露读取和命令，返利记录三个只读组件仍装配命令。逐个迁移为有类型的业务命令和资源查询，复用传输及会话检查。

**共享组件被放在偶然先使用它的功能内。** [用量](../../web/src/features/usage/index.tsx#L56) 从订单取日期控件，返利管理另写日期弹出层。[个人订单](../../web/src/features/user-orders/index.tsx#L28)、订阅、兑换共享个人设置下的 `ContentSection`。付款优惠和返利设置从用户管理取 `UserIdentity`。页面设置从功能设置借选择表，从旧渠道目录借错误分类。安全审计从功能设置借审计与返利默认草稿。前端纯展示放实际使用的共享层，配置默认来自配置契约。权限可见性以已经读取并验证的配置为准。

**条款正文有合理复用，样式仍能进一步隔离。** [管理预览](../../web/src/features/legal-settings/draft-editor.tsx#L11) 同时导入 `LegalArticle` 和整个阅读器样式。正文基础排版由正文模块拥有，公开页的三栏、粘性顶栏和目录属阅读器布局。PDF 有独立入口，清理生产 UI 时需保留发布渲染依赖。现行阅读范围见 [条款中心与登录同意](../LEGAL_CENTER_DESIGN.md)。

### 大文件的职责拆点

| 现有文件 | 行数 | 可单独审查和验收的边界 |
| --- | ---: | --- |
| `usage/usage-insights-grid.tsx` | 906 | 四个重复的图表面板外壳、各图表配置、图例和数据表。 |
| `accounts/index.tsx` | 893 | 路由筛选和查询、行选择及批量操作、列表与详情入口。已有 `accounts/query-cache.ts` 可以继续承接账户查询族。 |
| `usage/request-detail.tsx` | 829 | 请求详情查询与诊断下载、网络／分段耗时／用量展示、退出时还焦。复制按钮 [当前仅按鼠标悬停显现](../../web/src/features/usage/request-detail.tsx#L120)，需一起覆盖键盘和触屏。 |
| `usage/index.tsx` | 811 | 筛选、列表与汇总请求，导出操作，表格和弹层组装。 |
| `gateway-settings/pricing-settings.tsx` | 793 | 定价目录与分页、价格编辑、同步任务，独立核对中途失败和关闭回焦。 |
| `security-audit/index.tsx` | 783 | 访问权限和开关读取、筛选查询、移动摘要和详情。 |
| `subscriptions/index.tsx` | 749 | 计划目录、订阅列表、订阅操作及独立子表。 |

行数按当前文件逐行计数。旧审查标为超千行的账号详情、审计配置等已发生拆分，重构依据以上当前职责与实际复杂度。

## 设计复核

两份独立草案均选择保留现有目录并逐业务迁移。独立复核确认了路由表漂移、表格后台刷新和写入结果三处需要进入验收的边界。设计采用显式列表状态和写入结果，结合现有组件复用、业务查询归属、应用壳组合与用量图表分拆。

## 已落地并纳入回归的改动

- [会话 Store](../../web/src/stores/identity-session.ts#L46) 的登录和恢复共享完整快照读取，并关联用户和请求代际。
- [充值页](../../web/src/features/user-recharge/balance-form.tsx#L49) 已刷新实际的订单列表 Query。商务读、写 hook 已部分分开。
- [功能设置](../../web/src/features/feature-settings/index.tsx) 使用已合并的设置提交，与审计凭据的原子性沿用先前验证结果。
- Frame 的共享表体、移动保存栏、部分放弃对话框、两个旧渠道入口的目标权限和客户窄屏布局已部分或全部收敛。实施前逐项跑现行断言。

## 验证状态

重构前完成了文件、引用、路由、样式重复与前后端契约的静态反查。Python 3.13 tooling 通过 27 项。远端隔离快照 `82c1b3bbf0ed` 的构建、PDF 构建、类型检查及 Vitest 198 项通过。生产构建 Chromium 通过 134/138 项。三条手机场景改用当时的导航链接后通过，图表场景在开发服务器通过。
