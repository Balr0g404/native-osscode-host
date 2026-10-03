// The classes of the `vscode` API taken from VS Code's own implementation,
// from the per-class modules rather than `extHostTypes.ts`: that file keeps
// every class it defines alive (they are wrapped in `es5ClassCompat`), which
// would load hundreds of classes the host never uses.
export { Position } from 'src/vs/workbench/api/common/extHostTypes/position';
export { Range } from 'src/vs/workbench/api/common/extHostTypes/range';
export { Selection } from 'src/vs/workbench/api/common/extHostTypes/selection';
export { TextEdit, EndOfLine } from 'src/vs/workbench/api/common/extHostTypes/textEdit';
export { WorkspaceEdit, FileEditType } from 'src/vs/workbench/api/common/extHostTypes/workspaceEdit';
export { Location } from 'src/vs/workbench/api/common/extHostTypes/location';
export {
  Diagnostic, DiagnosticRelatedInformation, DiagnosticSeverity, DiagnosticTag,
} from 'src/vs/workbench/api/common/extHostTypes/diagnostic';
export { SnippetString } from 'src/vs/workbench/api/common/extHostTypes/snippetString';
export { SymbolInformation, SymbolKind, SymbolTag } from 'src/vs/workbench/api/common/extHostTypes/symbolInformation';
