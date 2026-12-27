# 账号错误状态设计方案

日期为 2026-12-27

## 目标

当上游明确拒绝账号凭据时，账号管理页应及时显示错误并阻止普通流量继续选中该账号。可恢复的 OAuth 账号仍应自动刷新，刷新成功后自动恢复。单次请求失败、模型级限制和临时上游故障不应误伤整个账号。

## 当前实现与审查结论

Ovload 已有账号状态所需的持久化事实，包括 `credential_state`、`last_error_reason`、`last_error_message`、令牌过期时间和下次刷新时间。账号启用状态、额度状态和运行时冷却也分别存储。核心 `resolve_account_status` 负责账号状态投影，管理员 SQL 列表和内存投影需要保持相同判定。

OpenAI 401 会转换为 `CredentialExpired`。有效 OAuth 刷新令牌存在时，系统保留凭据并安排立即刷新，投影应显示错误。不可恢复的拒绝会落为终态凭据错误。刷新成功再清除凭据错误。

已发现的落库缺口在 `src/crates/providers/openai/src/provider/upstream_adapter.rs`。适配器调用 `selector.record_failure` 后丢弃写入结果。CAS 冲突或存储失败会让实际请求返回 401，但账号事实未更新，也没有该分支的写入失败日志。连接测试经过诊断请求链，可能触发相同写回分支。

## 参考实现

| 项目 | 观察到的做法 | 对 Ovload 的启示 |
| --- | --- | --- |
| New API | 渠道整体状态与多 Key 的单 Key 状态分开维护，保存错误原因和时间。自动禁用经过错误分类和自动禁用策略控制，并在状态更新时同步缓存和可用能力。 | 只对明确的凭据拒绝更新账号健康，避免把模型错误、临时错误都当成账号坏掉。保留人工停用优先级。 |
| CLIProxyAPI（CPA） | 认证记录有 `active`、`pending`、`refreshing`、`error`、`disabled` 等生命周期状态。凭据持久化协议保护 credential version 和 generation，避免迟到保存覆盖较新的刷新结果。 | 错误写入要有明确结果；更新必须受 revision fence 保护。失败响应与持久化失败都要可观测。 |
| Sub2API | 账号错误会持久化 `status=error`、错误信息，并设置 `schedulable=false`。调度查询过滤不可调度账号，错误展示由持久化状态驱动。 | 管理状态和调度效果必须来自一致的持久化事实，不能只刷新前端缓存。 |

### 参考源码

- [New API 渠道状态与多 Key 更新](https://github.com/QuantumNous/new-api/blob/32ce8e9914e5d767d2dfe8b10cbbf51150607db8/model/channel.go#L804-L964)
- [New API 定时渠道测试与自动禁用门槛](https://github.com/QuantumNous/new-api/blob/32ce8e9914e5d767d2dfe8b10cbbf51150607db8/controller/channel-test.go#L965-L1013)
- [CLIProxyAPI 认证状态定义](https://github.com/router-for-me/CLIProxyAPI/blob/41c5a700726273757b3b754fea054f6ebc31e68d/sdk/cliproxy/auth/status.go#L1-L20)
- [CLIProxyAPI 认证持久化协议](https://github.com/router-for-me/CLIProxyAPI/blob/41c5a700726273757b3b754fea054f6ebc31e68d/sdk/cliproxy/auth/store.go#L15-L30)
- [Sub2API 账号错误写入](https://github.com/Wei-Shaw/sub2api/blob/97961b43669befc1e4f8eb8771405adcc60d889c/backend/internal/repository/account_repo.go#L1516-L1527)
- [Sub2API 前端错误状态展示](https://github.com/Wei-Shaw/sub2api/blob/97961b43669befc1e4f8eb8771405adcc60d889c/frontend/src/components/account/AccountStatusIndicator.vue#L284-L289)

这些项目的服务对象和调度语义不同。New API 管理的是渠道及渠道密钥，CLIProxyAPI 管理的是认证文件，Sub2API 管理的是订阅账号。方案借鉴错误持久化、调度过滤和并发保护原则，不复制其状态枚举或自动禁用策略。

## 建议方案

### 状态归属

继续复用现有字段和 `resolve_account_status`，不新建平行状态表或第二套状态枚举。

- 凭据事实由 Provider 解释并写入，包括可用、待验证、过期、无效、封禁和最近一次凭据错误。
- 配额状态继续只表示配额耗尽与恢复时间。
- 429 等临时限流继续使用运行时 cooldown。
- 人工启用状态继续由 `enabled` 表达，并优先于其他状态显示为已停用。
- 管理员列表、单账号详情和运行时账号筛选统一使用已有投影语义。SQL 只负责高效筛选和分页，条件必须与核心投影一致。

### 失败分类

| 结果 | 账号事实 | 普通调度 |
| --- | --- | --- |
| 已发送请求后收到明确 401 凭据拒绝，OAuth 有刷新令牌且仍在恢复窗口内 | 状态记为 `access_token_expired`，保存安全错误摘要，安排立即刷新 | 显示错误，不让普通请求继续选用。后台刷新器仍可处理该凭据 |
| 401 且没有可用刷新令牌，或已超出恢复窗口 | 写入终态过期或无效凭据 | 不可调度，等待重新授权或管理员恢复 |
| 明确账号级封禁或认证无效 | 写入对应终态凭据原因 | 不可调度 |
| 模型无权限、请求格式不支持、策略拒绝 | 记录本次请求失败，不把凭据标成错误 | 保持原账号状态 |
| 429、额度耗尽 | 更新对应 cooldown 或额度事实 | 由限流或额度规则决定 |
| 5xx、超时、连接故障 | 记录请求级故障，需要时使用既有重试或冷却机制 | 不直接永久禁用账号 |
| 请求未发送 | 不写入上游账号错误 | 保持原状态 |

错误分类应继续以 Provider 已有错误分类为准，不单独通过错误消息包含的字符串猜测凭据状态。

### 写入与并发规则

1. 所有真实上游失败入口，包括普通模型请求、适配器请求和管理员连接测试，都调用 Provider 现有的 `selector.record_failure`。
2. 使用账号快照的 credential revision 执行 CAS。新凭据已轮换或账号事实已被更新时，旧请求不能覆盖新事实。
3. 适配器不得忽略 `record_failure` 返回值。写入失败时保留原始请求错误，同时输出带 account ID、revision 和错误类别的结构化警告。不得记录令牌或完整上游响应。
4. revision conflict 要标记为过期观察，不应盲目重试写入旧结果。是否需要用最新快照重新评估，交由已有 Provider 逻辑按当前凭据版本判断。
5. 401 设为待刷新后，如果后台刷新失败，状态保持错误并更新退避时间。刷新成功通过现有 CAS 清除错误并恢复正常。
6. 已有账号列表缓存失效仍保留在连接测试完成处，负责让 UI 重新读取。它不承担服务端状态写入职责。

### 代码落点

- `src/crates/providers/openai/src/provider/upstream_adapter.rs`：处理并记录账号状态写入失败，不再丢弃结果。
- `src/crates/providers/openai/src/provider/failure.rs` 与 `src/crates/providers/openai/src/credential/selector.rs`：保留现有错误映射和恢复责任，避免重复分类。
- `src/crates/core/src/account/model.rs`：继续作为唯一账号状态投影规则。
- `src/crates/store/src/postgres/provider_accounts/admin_queries.rs`：保持 SQL 列表过滤和计数与核心投影一致。
- `src/crates/admin/src/use_case/accounts/mod.rs`：连接测试保持调用真实 probe 请求链，不另造一套账号错误写入口。

## 验收测试

1. 在 PostgreSQL 集成测试中，从一个 Ready OAuth 账号经过 `record_failure(401)` 写入错误后，查询管理员列表应得到 `Error`，Error 筛选和全局汇总同步增加。
2. 同一状态事实在账号单条读取、批量列表及内存投影中都得到相同结果。
3. 有刷新令牌的未过期账号发生 401 后，不再被普通模型请求选中，但刷新候选查询能在 `next_refresh_at` 到期时取到它。
4. 刷新成功清除错误，列表恢复 Normal；旧 revision 的迟到成功或失败不能覆盖较新凭据事实。
5. 无刷新令牌的 401 落为终态错误；请求未发送、模型级失败和 5xx 不把账号标为凭据错误。
6. 写入数据库失败时，请求仍返回原始失败，日志能定位账号和 revision，且不泄露秘密。
7. 连接测试以模拟上游 401 运行到完整 probe 和持久化链路，确认弹窗结束前后管理员列表均显示 Error。纯前端 API mock 测试不能替代该后端回归测试。

## 明确不做

- 不把所有连接测试失败一律标成账号 Error。
- 不为每种模型错误创建账号级持久化状态。
- 不照搬 New API 的渠道自动禁用配置，也不将 401 直接改成人工不可恢复的 disabled。
- 不新增数据库字段、迁移或依赖。现有事实足以表达上述生命周期。

## 实施边界

这份文档提出最小修复方案，没有改动应用代码、数据库或生产部署。实现前应先新增并运行验收测试，再修复适配器的静默写入失败；若测试暴露统一投影或 refresh candidate 查询的不一致，再按最小范围修复。
