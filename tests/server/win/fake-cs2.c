/* Stand-in for CS2's Windows server (game/bin/win64/cs2.exe), for tests under Wine only. Like the real one it reads
   commands only from a console: with a pipe for stdin it says "CTextConsoleWin::GetLine: !GetNumberOfConsoleInputEvents"
   over and over and never sees a command. It answers "status", echoes everything as "got: <line>", exits 0 on "quit".
   Build: x86_64-w64-mingw32-gcc -O2 -o cs2.exe fake-cs2.c */
#include <windows.h>
#include <stdio.h>
#include <string.h>

int main(int argc, char **argv) {
  HANDLE in = GetStdHandle(STD_INPUT_HANDLE);
  char line[512]; int n = 0;
  printf("FAKE-CS2 args:"); for (int i = 1; i < argc; i++) printf(" %s", argv[i]); printf("\n");
  printf("Gameserver logged on to Steam, assigned identity steamid:1\n");
  printf("Network socket 'server' opened on port 27015\n");
  printf("Host activate: Loading (de_dust2)\n");
  fflush(stdout);
  for (;;) {
    DWORD events = 0;
    if (!GetNumberOfConsoleInputEvents(in, &events)) {
      printf("CTextConsoleWin::GetLine: !GetNumberOfConsoleInputEvents\n"); fflush(stdout); Sleep(50); continue;
    }
    if (!events) { Sleep(20); continue; }
    INPUT_RECORD rec; DWORD got = 0;
    if (!ReadConsoleInputA(in, &rec, 1, &got) || !got || rec.EventType != KEY_EVENT || !rec.Event.KeyEvent.bKeyDown) continue;
    char c = rec.Event.KeyEvent.uChar.AsciiChar;
    if (c == '\r' || rec.Event.KeyEvent.wVirtualKeyCode == VK_RETURN) {
      line[n] = 0; n = 0;
      if (!line[0]) continue;
      printf("got: %s\n", line);
      if (!strcmp(line, "status")) printf("players  : 0 humans, 0 bots (10 max) (not hibernating) (unreserved)\n");
      if (!strcmp(line, "quit")) { printf("Quitting\n"); fflush(stdout); return 0; }
      fflush(stdout);
    } else if (c && n < (int)sizeof line - 1) line[n++] = c;
  }
}
