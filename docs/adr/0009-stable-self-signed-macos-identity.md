# macOS 应用使用自签名代码签名证书固定签名身份

Status: Accepted

Foldclip 的辅助功能（Accessibility）与完全磁盘访问授权由 macOS TCC 按签名的指定需求（designated requirement）绑定；ad-hoc 签名的身份就是每次构建都不同的 cdhash，因此通过 Homebrew Cask 升级或重装后授权即失效，**Auto-Paste** 与 **Sequential Paste** 随之退化为仅复制到剪贴板。构建与发布流程改为使用一把自签名的代码签名证书（钥匙串访问「证书助理」或 `openssl` 生成后导入钥匙串均可，无需 Apple 开发者账号），标识固定为 `identifier "com.foldclip.app" and certificate leaf = H"<证书哈希>"`，只要证书不变，所有构建共享同一身份，TCC 授权跨版本保留；本地开发未配置该证书时仍回退 ad-hoc 签名。不启用 hardened runtime、时间戳与公证：当前分发渠道（Cask 已清除隔离属性）不要求，引入它们只会增加发布复杂度。

## Considered Options

- **维持 ad-hoc 签名**：零配置、无需任何证书；但每次升级都重置辅助功能授权，升级后依次粘贴「始终只有第一条」且用户难以自行定位原因，对依赖辅助功能的剪贴板工具不可接受。
- **免费的 Apple Development 证书**：身份由 Apple 签发；但证书一年过期，续期后身份改变，TCC 授权同样被重置，且需要 Apple ID 与设备注册。
- **付费的 Developer ID 证书**：身份稳定并可配合公证；但需要付费开发者账号，对一个不经 Mac App Store 或 Gatekeeper 公证分发的早期项目是多余的门槛。

## Consequences

- 从 0.1.0（ad-hoc）升级到首个自签名版本时，TCC 授权会因身份变化再失效一次，需要在 Cask caveats 与版本发布说明中明确提示重新授权一次；此后升级不再重置。
- 本地开发构建与 CI 产物身份不同，在两者之间切换安装会重置一次授权，仅影响开发者自己。
- 签名证书（.p12）与其密码仅以 GitHub Secrets 提供，不得提交到仓库；证书泄露只影响签名身份的可信度，不影响 Gatekeeper 判定。
- 不启用 hardened runtime 与公证；若未来需要经 Gatekeeper 直接分发（不经 Cask 清除隔离属性），以新 ADR 取代本决定，转向 Developer ID 与公证。
