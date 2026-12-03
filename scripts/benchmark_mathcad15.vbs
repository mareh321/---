Option Explicit

Dim app, sheet, inputExpr, editExpr, fields, action, result, region, equation
Set app = CreateObject("Mathcad.Application")
Set sheet = Nothing
WScript.StdOut.WriteLine app.Version

Do Until WScript.StdIn.AtEndOfStream
    fields = Split(WScript.StdIn.ReadLine, Chr(9))
    action = fields(0)
    If action = "quit" Then Exit Do
    On Error Resume Next
    Err.Clear
    result = "ok"
    Select Case action
        Case "open"
            Set sheet = app.Worksheets.Open(fields(1))
        Case "close"
            sheet.Close 0
            Set sheet = Nothing
        Case "prepare"
            For Each region In sheet.Regions
                If region.Tag = "bench_input" Then Set inputExpr = region.MathInterface
                If region.Tag = "bench_edit" Then Set editExpr = region.MathInterface
            Next
        Case "full"
            sheet.Recalculate
        Case "input"
            inputExpr.XML = "<ml:define xmlns:ml=""http://schemas.mathsoft.com/math30""><ml:id>n</ml:id><ml:real>" & fields(1) & "</ml:real></ml:define>"
        Case "edit"
            editExpr.XML = "<ml:define xmlns:ml=""http://schemas.mathsoft.com/math30""><ml:id>p</ml:id><ml:apply><ml:mult/><ml:id>n</ml:id><ml:real>" & fields(1) & "</ml:real></ml:apply></ml:define>"
        Case "value"
            result = CStr(sheet.GetValue(fields(1)).Real)
        Case "evaluation"
            result = ""
            For Each region In sheet.Regions
                Set equation = region.MathInterface
                If Not equation Is Nothing Then
                    If InStr(equation.XML, "<ml:eval") = 1 Then result = equation.XML
                End If
            Next
        Case "html"
            sheet.SaveAs fields(1), 3
        Case Else
            result = "error: unknown action " & action
    End Select
    If Err.Number <> 0 Then result = "error: " & Err.Number & " " & Err.Description
    WScript.StdOut.WriteLine Replace(Replace(result, vbCr, " "), vbLf, " ")
    On Error GoTo 0
Loop

If Not sheet Is Nothing Then sheet.Close 0
