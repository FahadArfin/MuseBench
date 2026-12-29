export const CHAT_TOOLSET='run.toolset=["read_file","search","write_file","web_search"]';

// Use the shell-disabled source permission arguments and preserve Ask me. The
// reviewed static registry further excludes independent agents and extensions.
export function noShellChatPresentation(options,{permissions,limits}){
 return {planning:false,planReadOnlyEnforced:false,permissionProfile:':ask-me',permissionDescription:'Each request starts an independent Windows sandboxed run. Ask me approvals apply. It can write files in the selected workspace and use native web search. File reads follow the native sandbox. Shell, direct web fetch, interactive input, extensions and contributor agents are disabled.',
  permissionArguments:[...permissions,'--contributor-mode','off','-c',CHAT_TOOLSET],runOptions:options,runLimits:limits,
  effectiveShellEnabled:false,effectiveFullAccess:false,webSearchEnabled:true,webFetchEnabled:false,publicWebEnabled:false};
}
