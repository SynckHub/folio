; SPDX-License-Identifier: Apache-2.0
; What only Folio's installer has. script/release/setup.iss of the shared code includes it.
[Files]
Source: "{#Input}\bin\folio.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "{#Folder}\icon\Folio File.ico"; DestDir: "{app}"; Flags: ignoreversion

[Registry]
Root: HKCU; Subkey: "Software\Classes\Folio.Document"; ValueType: string; ValueData: "Folio document"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Folio.Document\DefaultIcon"; ValueType: string; ValueData: "{app}\Folio File.ico"
Root: HKCU; Subkey: "Software\Classes\Folio.Document\shell\open\command"; ValueType: string; ValueData: """{app}\folio.exe"" ""%1"""
Root: HKCU; Subkey: "Software\Classes\folio"; ValueType: string; ValueData: "URL:Folio"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\folio"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\folio\shell\open\command"; ValueType: string; ValueData: """{app}\folio.exe"" ""%1"""
; What the browser brings a sign-in back with.
Root: HKCU; Subkey: "Software\Classes\synckhub-folio"; ValueType: string; ValueData: "URL:Folio"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\synckhub-folio"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\synckhub-folio\shell\open\command"; ValueType: string; ValueData: """{app}\folio.exe"" ""%1"""
Root: HKCU; Subkey: "Software\Classes\.folio"; ValueType: string; ValueData: "Folio.Document"; Flags: uninsdeletevalue uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\.fdoc"; ValueType: string; ValueData: "Folio.Document"; Flags: uninsdeletevalue uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\.fsheet"; ValueType: string; ValueData: "Folio.Document"; Flags: uninsdeletevalue uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\.fslides"; ValueType: string; ValueData: "Folio.Document"; Flags: uninsdeletevalue uninsdeletekeyifempty
; What a program such as SynckHub gives to Folio to review.
Root: HKCU; Subkey: "Software\Classes\Folio.Review"; ValueType: string; ValueData: "Folio review"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Folio.Review\DefaultIcon"; ValueType: string; ValueData: "{app}\folio.exe,0"
Root: HKCU; Subkey: "Software\Classes\Folio.Review\shell\open\command"; ValueType: string; ValueData: """{app}\folio.exe"" ""%1"""
Root: HKCU; Subkey: "Software\Classes\.folioreview"; ValueType: string; ValueData: "Folio.Review"; Flags: uninsdeletevalue uninsdeletekeyifempty
; Offered for Office files, in "Open with" and among the default apps. The person's own
; choice for them stays.
Root: HKCU; Subkey: "Software\Classes\Folio.Word"; ValueType: string; ValueData: "Word document"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Folio.Word\DefaultIcon"; ValueType: string; ValueData: "{app}\folio.exe,0"
Root: HKCU; Subkey: "Software\Classes\Folio.Word\shell\open\command"; ValueType: string; ValueData: """{app}\folio.exe"" ""%1"""
Root: HKCU; Subkey: "Software\Classes\Folio.Excel"; ValueType: string; ValueData: "Excel workbook"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Folio.Excel\DefaultIcon"; ValueType: string; ValueData: "{app}\folio.exe,0"
Root: HKCU; Subkey: "Software\Classes\Folio.Excel\shell\open\command"; ValueType: string; ValueData: """{app}\folio.exe"" ""%1"""
Root: HKCU; Subkey: "Software\Classes\Folio.PowerPoint"; ValueType: string; ValueData: "PowerPoint presentation"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Folio.PowerPoint\DefaultIcon"; ValueType: string; ValueData: "{app}\folio.exe,0"
Root: HKCU; Subkey: "Software\Classes\Folio.PowerPoint\shell\open\command"; ValueType: string; ValueData: """{app}\folio.exe"" ""%1"""
Root: HKCU; Subkey: "Software\Classes\.docx\OpenWithProgids"; ValueType: string; ValueName: "Folio.Word"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\{#Id}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".docx"; ValueData: "Folio.Word"
Root: HKCU; Subkey: "Software\Classes\.docm\OpenWithProgids"; ValueType: string; ValueName: "Folio.Word"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\{#Id}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".docm"; ValueData: "Folio.Word"
Root: HKCU; Subkey: "Software\Classes\.dotx\OpenWithProgids"; ValueType: string; ValueName: "Folio.Word"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\{#Id}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".dotx"; ValueData: "Folio.Word"
Root: HKCU; Subkey: "Software\Classes\.dotm\OpenWithProgids"; ValueType: string; ValueName: "Folio.Word"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\{#Id}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".dotm"; ValueData: "Folio.Word"
Root: HKCU; Subkey: "Software\Classes\.xlsx\OpenWithProgids"; ValueType: string; ValueName: "Folio.Excel"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\{#Id}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".xlsx"; ValueData: "Folio.Excel"
Root: HKCU; Subkey: "Software\Classes\.xlsm\OpenWithProgids"; ValueType: string; ValueName: "Folio.Excel"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\{#Id}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".xlsm"; ValueData: "Folio.Excel"
Root: HKCU; Subkey: "Software\Classes\.csv\OpenWithProgids"; ValueType: string; ValueName: "Folio.Excel"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\{#Id}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".csv"; ValueData: "Folio.Excel"
Root: HKCU; Subkey: "Software\Classes\.tsv\OpenWithProgids"; ValueType: string; ValueName: "Folio.Excel"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\{#Id}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".tsv"; ValueData: "Folio.Excel"
Root: HKCU; Subkey: "Software\Classes\.pptx\OpenWithProgids"; ValueType: string; ValueName: "Folio.PowerPoint"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\{#Id}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".pptx"; ValueData: "Folio.PowerPoint"
Root: HKCU; Subkey: "Software\Classes\.pptm\OpenWithProgids"; ValueType: string; ValueName: "Folio.PowerPoint"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\{#Id}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".pptm"; ValueData: "Folio.PowerPoint"
Root: HKCU; Subkey: "Software\Classes\.potx\OpenWithProgids"; ValueType: string; ValueName: "Folio.PowerPoint"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\{#Id}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".potx"; ValueData: "Folio.PowerPoint"
Root: HKCU; Subkey: "Software\Classes\.potm\OpenWithProgids"; ValueType: string; ValueName: "Folio.PowerPoint"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\{#Id}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".potm"; ValueData: "Folio.PowerPoint"
Root: HKCU; Subkey: "Software\Classes\.ppsx\OpenWithProgids"; ValueType: string; ValueName: "Folio.PowerPoint"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\{#Id}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".ppsx"; ValueData: "Folio.PowerPoint"
Root: HKCU; Subkey: "Software\Classes\.ppsm\OpenWithProgids"; ValueType: string; ValueName: "Folio.PowerPoint"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\{#Id}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".ppsm"; ValueData: "Folio.PowerPoint"
Root: HKCU; Subkey: "Software\{#Id}\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "Documents, sheets and presentations"
