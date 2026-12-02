# NanoPDF documentation

Start with the [README](../README.md)
for a product overview, inherited PDF workflows and NanoPDF additions.
The guides below separate everyday use from implementation and release evidence.

## Using NanoPDF

| Guide | Contents |
| --- | --- |
| [NanoDoc reading](nanodoc.md) | Sign in, enable enhancement, hover blocks to copy complete paragraphs/tables, and recover from errors. |
| [Page display](page-display.md) | Page layouts and display behavior. |
| [Editing text](editing-existing-text.md) | Existing-text editing and its limitations. |
| [Editing images](editing-images.md) | Image editing and transforms. |
| [Editing multiple objects](editing-multiple-objects.md) | Multi-object selection and editing. |
| [Word count](word-count.md) | Counting scope and behavior. |
| [Batch CLI](cli-batch.md) | Batch conversion, OCR and optimization. |
| [MCP](mcp.md) | Explicit installation, client configuration and confinement. |
| [Automation tools](../crates/automation/README.md) | JSON scripts, tool contracts and adding a tool. |

## Development and releases

| Guide | Contents |
| --- | --- |
| [Development](development.md) | Platform dependencies, builds, runtime configuration, logs and local checks. |
| [Architecture](architecture.md) | Workspace layers, rendering, editing, NanoDoc integration and automation. |
| [NanoDoc technical reference](nanodoc-selection.md) | Element-copy interaction, table data, OAuth, caching, tools, limits and validation. |
| [NanoDoc client](../crates/nanodoc-client/README.md) | UI-independent service client and element-data adapter. |
| [Release guide](releasing.md) | Versioning, packaging, signing, licence staging and release acceptance. |
| [Branding](branding.md) | NanoPDF identity, authorized logo and retained upstream references. |
| [Localization](localization.md) | Translation catalogs and contributor workflow. |
| [Contributors](contributors.md) | Contributor credits and chosen display names. |
| [Licensing self-check](licensing-self-check.md) | Asset/dependency licence review and remaining checks. |
| [Form performance](form-performance.md) | Reproducible form workloads and measurement limits. |
| [Windows renderer startup](windows-renderer-startup.md) | Renderer failure diagnosis and fallback behavior. |

Repository rules live in [AGENTS.md](../AGENTS.md) and [CLAUDE.md](../CLAUDE.md).
Asset provenance is recorded in [ATTRIBUTION.toml](../ATTRIBUTION.toml);
[ATTRIBUTION.md](../ATTRIBUTION.md) is generated. Each library's README, where
present, describes its API and tests.

## Status and planning

| Reference | How to read it |
| --- | --- |
| [Roadmap](../ROADMAP.md) | Delivered capabilities, current engineering work, future directions and validation limits. |
| [Milestones and delivery gates](roadmap.md) | NanoPDF/native PDF workstreams, technical scope, evidence and acceptance requirements. |
| [Feature checklist](../parity/acrobat-features.toml) | Per-feature status and cited tests; reproduce with `cargo xtask parity --json`. |

The inherited assessments below compare PDF workflows with public specifications
and target applications. Read their review dates before relying on their claims,
counts or estimates. They are backlog context rather than current release promises.

- [Ranked gaps](gaps.md) and [target-app assessment](target-app-parity.md)
- [PDF specification](pdf-spec-parity.md) and [file formats](file-format-parity.md)
- [UI](ui-parity.md), [localization](localization-parity.md) and [hardware](hardware-parity.md)
- [egui integration](egui-integration.md) and [PDF processing](pdf-processing.md)

## Documentation maintenance

Keep product summaries in the READMEs, user instructions in guides and detailed
contracts/evidence in technical references. Describe supported capabilities,
current technical decisions, known limits and acceptance requirements. Update
the relevant capability or gate directly when the implementation changes.
Link to the manifest for the current version; distinguish implemented features
from package/platform acceptance. Public instructions must be usable without the
local-only `plan/` directory. New images and sample documents require the asset
provenance and licence checks in [AGENTS.md](../AGENTS.md).
