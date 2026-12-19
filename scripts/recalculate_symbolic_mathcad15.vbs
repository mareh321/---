' Run on a fresh directory from prepare_symbolic_mathcad15.py only.
Option Explicit
Dim app, sheet, fs, f, dir, target, failed, count
If WScript.Arguments.Count <> 1 Then WScript.Quit 2
Set fs = CreateObject("Scripting.FileSystemObject")
Set dir = fs.GetFolder(WScript.Arguments(0))
If Not fs.FolderExists(dir.Path & "\out") Then WScript.Quit 2
Set app = CreateObject("Mathcad.Application")
failed = 0
count = 0
For Each f In dir.Files
    If LCase(fs.GetExtensionName(f.Name)) = "xmcd" Then
        target = dir.Path & "\out\" & f.Name
        If fs.FileExists(target) Then
            WScript.Echo "Output already exists: " & f.Name
            failed = failed + 1
        Else
            WScript.Echo f.Name
            On Error Resume Next
            Err.Clear
            Set sheet = app.Worksheets.Open(f.Path)
            If Err.Number = 0 Then
                sheet.Recalculate
                If Err.Number = 0 Then sheet.SaveAs target
                If Err.Number <> 0 Or Not fs.FileExists(target) Then
                    WScript.Echo "Calculation/save failed: " & Err.Description
                    failed = failed + 1
                Else
                    count = count + 1
                End If
                sheet.Close 0
            Else
                WScript.Echo "Open failed: " & Err.Description
                failed = failed + 1
            End If
            On Error GoTo 0
        End If
    End If
Next
WScript.Echo count & " saved, " & failed & " file errors"
If failed > 0 Or count = 0 Then WScript.Quit 1
