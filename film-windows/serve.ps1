$listener = New-Object System.Net.HttpListener
$listener.Prefixes.Add("http://127.0.0.1:8799/")
$listener.Prefixes.Add("http://localhost:8799/")
8801..8830 | ForEach-Object { $listener.Prefixes.Add("http://127.0.0.1:$_/") }
$listener.Start()
while ($true) {
  $context = $listener.GetContext()
  $file = Join-Path $PSScriptRoot "$($context.Request.Url.AbsolutePath.Trim('/')).html"
  $found = Test-Path -LiteralPath $file -PathType Leaf
  $body = [Text.Encoding]::UTF8.GetBytes($(if ($found) { Get-Content -Raw -LiteralPath $file } else { "not found" }))
  $context.Response.StatusCode = if ($found) { 200 } else { 404 }
  $context.Response.ContentType = "text/html; charset=utf-8"
  $context.Response.OutputStream.Write($body, 0, $body.Length)
  $context.Response.Close()
}
