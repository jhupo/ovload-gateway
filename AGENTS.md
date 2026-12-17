# Project Workflow

- Run all Cargo builds/tests, frontend builds/installs, and Docker builds on `root@47.96.235.250:18422`, never on this workstation. Local static inspection, Python `tests/tooling` checks, and Git operations are allowed.
- Never place SSH credentials, application secrets, or private keys in tracked files, CLI arguments, logs, or images; verify host keys via `~/.ssh/known_hosts`.
- On the remote host, work inside an isolated Ovload directory/Compose project and preserve unrelated containers, images, and volumes.
- Report the deployed revision, test outcome, and access URL, or state explicitly when deployment was not performed.

## Default release workflow

For future application changes, complete the following steps in order without waiting for separate deployment confirmation unless the user requests a different scope. Documentation-only changes do not trigger deployment.

1. Edit the code on this workstation. Review the diff, stage only files for the requested change, commit locally, and push to the corresponding branch on `origin`. Record the pushed commit SHA. Push directly over SSH. For HTTPS operations on this workstation, use the local proxy with `git -c http.proxy=http://127.0.0.1:12334`. If local push authentication is unavailable, transfer the committed Git bundle over verified SSH and push that exact commit from the server. Verify the remote SHA and pull locally through the proxy.
2. Connect to the server using `scripts/ovload_ssh.py`. In `/opt/ovload-gateway/repo`, check the branch and working tree, then pull the pushed branch with `git pull --ff-only`. Preserve existing server changes. If needed, use an isolated clean Ovload worktree. Verify that the build checkout matches the pushed SHA.
3. Build and test that revision on the server. Prefer the server's HTTP/SOCKS5 proxy on port `12334` for dependency downloads. Use `127.0.0.1:12334` from the host or a host-networked build container. Keep proxy settings scoped to the build.
4. After successful builds and tests, deploy the verified revision directly to the production `ovload-gateway` Compose project. Preserve the existing production configuration and data. If a required build or test fails, resolve the failure before deploying.
5. Verify the running image revision and container health. Open the deployed site in a real browser, exercise the changed user-facing flow with safe test data, and check the browser console for errors. Then verify the public endpoints at `https://gateway.ovload.com` (HTTP 200) and `/healthz` (HTTP 204). Report the results and any skipped checks.

本项目已获授权按上述流程提交、推送和部署应用变更。仅修改文档时跳过部署。

# 通用开发与协作规范

以用户明确的需求为目标，用最小必要改动完成任务。优先复用已有能力，不扩大范围，不引入未经用户选定的依赖。

**先问代码是否有必要，再问实现是否正确。** 不默认已有设计合理，也不把测试通过当作设计合理的证明。优先考虑复用、删除和简化，再决定是否新增代码。

## 沟通与需求理解

- 每次收到输入，在回答、查资料或动手前，先用一两句话说明你理解的目标和预期结果。追问或纠正时只说明本次变化，不照抄原话。
- 需求明确就继续。若歧义会改变交付结果、操作范围或数据安全，先问关键问题。新增依赖按下文的选库规则处理。
- 遇到页面交互、游戏或不熟悉的系统等跨领域需求，用户难以准确描述目标时，先列出相关专业术语，解释效果与区别，再按触发条件、预期行为和可观察结果重写需求。若不同解释会产生明显不同的效果，先让用户选定方向。需求已清楚时不必罗列术语。
- 按用户要求区分咨询、设计、审查和实现。仅要求审查时先报告问题，不直接修改。未经授权不提交、推送、打标签或发布。

## 开发原则

1. **功能优先**：先解决实际问题。
2. **单一职责**：一个模块只处理明确的职责。
3. **简洁优先**：能用一个函数解决的，不额外创建类。
4. **框架优先**：已有框架能力不重复实现。
5. **不做兼容**：直接采用最终确定的接口。
6. **不过度设计**：不为尚不存在的需求增加复杂度。
7. **不重复校验**：同一约束由一个明确的模块负责。
8. **源码英文**：前端与 Rust 代码、注释及文档注释使用英文，用户界面文案使用 i18n，设计文档使用中文。
9. **遵循项目语言与框架**：前端使用项目现有 React、TypeScript、Tailwind CSS 和 shadcn/ui 组件。优先扩展或组合仓库已有组件，遵循其可访问性和交互约定。后端使用 Rust 2024 edition，遵循 workspace 的类型、错误处理、异步和安全约束，不引入未经选定的框架。

## 命名与格式化

- **前端**：使用项目现有 ESLint、TypeScript 和 Prettier 配置。React 组件和类型使用 `PascalCase`，变量、函数和 hook 使用 `camelCase`，遵循既有文件名约定，不为局部风格新增配置。
- **Rust**：遵循 Rust API Guidelines 与项目现有惯例，模块、函数、变量和字段使用 `snake_case`，类型和 trait 使用 `PascalCase`，常量和静态变量使用 `UPPER_SNAKE_CASE`。使用 `cargo fmt`，并遵循 workspace 中 Clippy 和 Rust lint 配置。
- `tests/tooling` 中的既有 Python 工具继续遵循其现有 Ruff 与测试配置。Python 仅用于这些仓库工具，不作为应用前后端的实现语言。

## 开发前检查与依赖选择

1. **先理解现有实现。** 阅读相关源码、调用关系和测试，确认当前行为与改动范围。遵循项目已有的目录、命名、代码风格和工具配置。
2. **查证并复用。** 优先直接使用项目、标准库、框架和现有依赖提供的类、函数、组件及生命周期机制。根据实际版本查阅类型定义、官方文档或源码，不猜测 API，不复制已有实现。
3. **按需联网找库。** 简单的项目专属业务规则直接实现。已有能力不足且需要实现通用功能时，先按需求和专业术语搜索 GitHub、包仓库及官方文档。无法联网时说明限制，不把未检索说成没有可用库。
4. **比较实现成本。** 优先使用成熟、单一功能、传递依赖少的库。比较引入和维护依赖的成本与自行实现的成本，不为小功能引入大型框架。没有合适的库时，只实现必要部分。
5. **由用户选择新增依赖。** 已有依赖或用户已明确选定的库可直接使用，无需重复确认。自行发现的新候选即使只有一个，也要先说明来源、功能覆盖、依赖成本、维护情况、许可证和推荐理由，供用户选择。选定前不安装、不改依赖文件、不编写绑定该库的集成代码。

## 设计与职责边界

- **明确职责归属。** 先明确当前模块负责什么、不负责什么。框架提供的机制交给框架，业务规则留给业务模块。公共层只依赖约定的协议，不要求调用方暴露内部状态或具体实现。
- **让抽象有实际用途。** 只有存在明确的职责边界、复用或替换需求时才增加抽象。优先组合，不为共享少量代码建立继承层次。不要为了目录对称、套用设计模式或控制行数而拆分文件，也不要把无关职责集中到通用模块中。
- **直接使用已有对象。** 语义、生命周期和约束一致时直接传递或复用。只有协议转换、持久化、资源管理或信任边界确实需要时，才引入独立模型、复制或包装。不要为每个执行阶段机械地定义一套相似结构。

## 公开接口、数据模型与配置

- **从最小用例设计接口。** 同一种能力优先提供一种自然的使用方式，遵循宿主框架的命名、参数和调用习惯。普通用法不应强制调用方理解内部流程、继承基类、构造额外对象或遵守无关的返回协议。高级能力按需使用，内部实现默认不公开。
- **逐项说明用途。** 每个公开参数、返回字段和状态都应有明确的使用方和可观察行为。不要预留没有实际行为或只有一个合法取值的可选项。检查正常入口能否使用声明的能力，以及不同入口的约束是否一致。
- **追踪数据去向。** 核对字段的来源、消费者和生命周期。对只赋值、复制或透传的字段，确认最终调用方是否需要；不能仅凭存在引用就认定必要，也不能仅凭仓库内没有消费者就删除公开字段。
- **约定优于配置。** 仅为实际部署差异、用户选择或必要运行控制增加配置。每项配置明确唯一来源、默认行为和作用范围。内部常量、算法中间值和可推导参数不作为重复输入；需保留历史快照或保证一致性时说明原因。

## 实现边界

- **只改必要部分。** 不顺手重构、优化或修复无关问题。已有模块能合理承载时，不另建文件、目录、抽象基类或纯转发包装。发现值得关注的其他问题，单独告知用户。
- **不写兼容性代码。** 仅对本次明确变更的接口，直接更新受影响的调用方、配置、示例、测试与文档。不为旧接口添加别名、双读双写、过渡适配器或版本猜测分支。不借机清理无关旧代码。涉及已有数据时显式处理迁移，不擅自删除数据。
- **禁止过度防御性编程。** 每个独立信任边界都要做必要校验；同一边界内直接使用已验证的数据。不为不可能的状态堆叠判空、反射探测、重复转换或兜底分支。保留权限、数据完整性和并发一致性检查，状态可能发生变化时才复核相应约束。
- **让错误可定位。** 只在能处理错误或补充必要上下文的位置捕获具体异常。不静默吞错，不用默认值掩盖失败，不在多层重复重试。

## 代码审查与交付前自检

收到 Review、架构检查、完整实现或交付请求时，同时审查功能正确性和设计必要性。按任务范围和风险选择检查深度，小改动只检查相关路径。阅读上下游代码不等于获准扩大修改或测试范围。

1. **对照需求。** 从用户确认的场景和最小使用示例出发，检查遗漏、额外功能和职责偏移。既检查实现是否符合设计，也检查设计是否仍符合需求。
2. **沿真实入口追踪。** 从调用方追到最终结果和资源释放，检查依赖方向、重复入口、无效状态、重复转换和重复校验。对照已有框架与依赖，识别可以直接复用的能力。
3. **检查运行行为。** 按实际风险核对正常、异常和边界路径，以及权限、并发、隔离、取消、超时、恢复和数据一致性。检查接口、配置、示例、测试与文档是否一致。
4. **单独做一次减法审查。** 逐项检查范围内的模块、类、函数、字段、参数、配置和公开接口：谁在使用？解决什么问题？为什么由这里负责？删除后哪个明确需求会受影响？如果从零开始，还会这样设计吗？重点寻找可删除的包装、可合并的重复逻辑和可交还框架或调用方的职责。
5. **区分建议和授权。** 实现任务中直接清理本次引入且不影响需求的冗余。涉及未获确认的公开能力删减、数据迁移或需求取舍，先说明影响并征求用户决定。不为减少行数牺牲清晰度、安全性或正确性。

## 验证与交付

- 以用户可观察的结果为验收条件。修复问题时先尝试复现，再验证修复；新增或改变行为时补充对应测试。
- 使用项目现有工具。测试、格式化、静态检查、类型检查和构建均限定在本次改动及其直接影响的最小范围。优先定位到具体用例、文件或模块。纯文档改动只检查内容、格式和链接，不跑业务测试。
- 只有用户明确要求，或局部验证不足以覆盖实际影响时，才扩大测试或工具检查范围，并先说明原因。全量检查不代表允许批量改写无关文件。
- Review 先报告发现，按影响排序，指出位置、原因、影响和建议。区分功能缺陷、架构问题、过度设计、可选优化和需求取舍，不把个人偏好当成缺陷。
- 交付时说明实际审查范围、改动、验证结果和未验证的内容。即使没有发现问题，也要说明检查边界；不以测试、静态检查或构建通过代替设计审查，不把局部结论说成全面保证。
