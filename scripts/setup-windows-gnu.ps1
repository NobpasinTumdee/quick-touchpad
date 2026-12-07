# ติดตั้ง llvm-dlltool สำหรับ toolchain x86_64-pc-windows-gnu (ทำครั้งเดียวต่อเครื่อง)
# - เพิ่ม component llvm-tools ของ rustup
# - คัดลอก llvm-ar.exe เป็น %USERPROFILE%\.cargo\bin\llvm-dlltool.exe (llvm-ar ทำงานเป็น dlltool ตามชื่อไฟล์)
# ใช้ชื่อ llvm-dlltool (ไม่ใช่ dlltool) เพื่อไม่ให้กระทบโปรเจกต์อื่นที่ยังลิงก์ด้วย GNU ld
$ErrorActionPreference = 'Stop'
rustup component add llvm-tools
$sysroot = (rustc --print sysroot).Trim()
$host_triple = ((rustc -vV | Select-String '^host:').ToString() -replace '^host:\s*', '').Trim()
$src = Join-Path $sysroot "lib\rustlib\$host_triple\bin\llvm-ar.exe"
$dst = Join-Path $env:USERPROFILE '.cargo\bin\llvm-dlltool.exe'
Copy-Item -Force $src $dst
Write-Host "installed $dst"
