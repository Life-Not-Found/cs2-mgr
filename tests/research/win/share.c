// Windows: can a file be replaced through one hardlink while another name of it is open?
// x86_64-w64-mingw32-gcc -O2 share.c -o share.exe ; run on Windows (or Wine) in an NTFS folder.
#include <windows.h>
#include <stdio.h>
static void put(const wchar_t *p, const char *s) {
  HANDLE h = CreateFileW(p, GENERIC_WRITE, 0, 0, CREATE_ALWAYS, 0, 0); DWORD n; WriteFile(h, s, strlen(s), &n, 0); CloseHandle(h);
}
static void try_(const char *what, DWORD share) {
  DeleteFileW(L"server.vpk"); DeleteFileW(L"client.vpk"); DeleteFileW(L"new.vpk");
  put(L"server.vpk", "old"); put(L"new.vpk", "new");
  if (!CreateHardLinkW(L"client.vpk", L"server.vpk", 0)) { printf("CreateHardLink failed: %lu\n", GetLastError()); return; }
  HANDLE h = CreateFileW(L"server.vpk", GENERIC_READ, share, 0, OPEN_EXISTING, 0, 0);   // the running server's handle
  BOOL aside = MoveFileExW(L"client.vpk", L"aside.vpk", 0); DWORD e1 = GetLastError();  // Steam: old file to steamapps/temp
  if (aside) MoveFileExW(L"aside.vpk", L"client.vpk", 0);
  BOOL repl = MoveFileExW(L"new.vpk", L"client.vpk", MOVEFILE_REPLACE_EXISTING); DWORD e2 = GetLastError();  // new file into place
  printf("server holds it open with %-32s move aside: %s (%lu), replace: %s (%lu)\n", what,
         aside ? "ok" : "FAILS", aside ? 0 : e1, repl ? "ok" : "FAILS", repl ? 0 : e2);
  CloseHandle(h); DeleteFileW(L"aside.vpk");
}
int main(void) {
  try_("FILE_SHARE_READ", FILE_SHARE_READ);
  try_("FILE_SHARE_READ|WRITE", FILE_SHARE_READ | FILE_SHARE_WRITE);
  try_("FILE_SHARE_READ|WRITE|DELETE", FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE);
  DeleteFileW(L"server.vpk"); DeleteFileW(L"client.vpk"); DeleteFileW(L"new.vpk");
  return 0;
}
