/* Stand-in for CS2's Windows server (game/bin/win64/cs2.exe), for tests under Wine only. Like the real one it reads
   commands only from a console: with a pipe for stdin it says "CTextConsoleWin::GetLine: !GetNumberOfConsoleInputEvents"
   over and over and never sees a command. With -usercon and +rcon_password it also takes commands over RCON (TCP on
   -port), answering there as the real server does. It answers "status", echoes everything as "got: <line>", exits 0
   on "quit".
   Build: x86_64-w64-mingw32-gcc -O2 -static -o cs2.exe fake-cs2.c -lws2_32
          (add -mwindows for a windowed program, which is what the real cs2.exe is) */
#include <winsock2.h>
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>

/* Runs one command; what it prints goes to `out`. Returns 1 for quit. */
static int run(const char *line, char *out, size_t size) {
  int n = snprintf(out, size, "got: %s\n", line);
  if (!strcmp(line, "status")) snprintf(out + n, size - n, "players  : 0 humans, 0 bots (10 max) (not hibernating) (unreserved)\n");
  if (!strcmp(line, "quit")) { snprintf(out + n, size - n, "Quitting\n"); return 1; }
  return 0;
}

static SOCKET lsock = INVALID_SOCKET, csock = INVALID_SOCKET;
static char pw[128] = "";
static unsigned char rbuf[65536]; static int rlen = 0;

static void rsend(int id, int type, const char *body) {
  int n = (int)strlen(body), size = n + 10; char p[4200];
  if (n > 4096) n = 4096, size = n + 10;
  memcpy(p, &size, 4); memcpy(p + 4, &id, 4); memcpy(p + 8, &type, 4); memcpy(p + 12, body, n); p[12 + n] = 0; p[13 + n] = 0;
  send(csock, p, n + 14, 0);
}

/* One look at the RCON socket; returns 1 when a command over it was quit. */
static int poll_rcon(void) {
  if (lsock == INVALID_SOCKET) return 0;
  if (csock == INVALID_SOCKET) {
    fd_set s; FD_ZERO(&s); FD_SET(lsock, &s); struct timeval t = {0, 0};
    if (select(0, &s, NULL, NULL, &t) == 1) { csock = accept(lsock, NULL, NULL); u_long nb = 1; ioctlsocket(csock, FIONBIO, &nb); rlen = 0; }
    return 0;
  }
  int got = recv(csock, (char *)rbuf + rlen, (int)sizeof rbuf - rlen, 0);
  if (got == 0 || (got < 0 && WSAGetLastError() != WSAEWOULDBLOCK)) { closesocket(csock); csock = INVALID_SOCKET; return 0; }
  if (got > 0) rlen += got;
  while (rlen >= 4) {
    int size, id, type; memcpy(&size, rbuf, 4);
    if (rlen < size + 4) break;
    memcpy(&id, rbuf + 4, 4); memcpy(&type, rbuf + 8, 4);
    char body[4096]; int bl = size - 10; if (bl > 4095) bl = 4095; memcpy(body, rbuf + 12, bl); body[bl] = 0;
    memmove(rbuf, rbuf + size + 4, rlen - size - 4); rlen -= size + 4;
    if (type == 3) { rsend(id, 0, ""); rsend(strcmp(body, pw) ? -1 : id, 2, ""); printf("rcon login %s\n", strcmp(body, pw) ? "refused" : "ok"); fflush(stdout); }
    else if (type == 2) {
      char out[1024]; int quit = run(body, out, sizeof out);
      printf("rcon from \"127.0.0.1\": command \"%s\"\n", body); fflush(stdout);
      rsend(id, 0, out);
      if (quit) { Sleep(100); return 1; }
    }
  }
  return 0;
}

int main(int argc, char **argv) {
  HANDLE in = GetStdHandle(STD_INPUT_HANDLE);
  char line[512]; int n = 0, port = 27015, usercon = 0;
  printf("FAKE-CS2 args:"); for (int i = 1; i < argc; i++) printf(" %s", argv[i]); printf("\n");
  for (int i = 1; i < argc; i++) {
    if (!strcmp(argv[i], "-usercon")) usercon = 1;
    if (!strcmp(argv[i], "-port") && i + 1 < argc) port = atoi(argv[i + 1]);
    if (!strcmp(argv[i], "+rcon_password") && i + 1 < argc) snprintf(pw, sizeof pw, "%s", argv[i + 1]);
  }
  if (usercon && pw[0]) {
    WSADATA w; WSAStartup(MAKEWORD(2, 2), &w);
    lsock = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in a = {0}; a.sin_family = AF_INET; a.sin_port = htons((u_short)port); a.sin_addr.s_addr = htonl(INADDR_ANY);
    if (bind(lsock, (struct sockaddr *)&a, sizeof a) || listen(lsock, 4)) { printf("rcon: cannot listen on %d\n", port); closesocket(lsock); lsock = INVALID_SOCKET; }
  }
  printf("Gameserver logged on to Steam, assigned identity steamid:1\n");
  printf("Network socket 'server' opened on port %d\n", port);
  printf("Host activate: Loading (de_dust2)\n");
  fflush(stdout);
  int complained = 0;
  for (;;) {
    if (poll_rcon()) return 0;
    DWORD events = 0;
    if (!GetNumberOfConsoleInputEvents(in, &events)) {
      /* the real server says this every frame; once is enough to see it in a test */
      if (!complained++) { printf("CTextConsoleWin::GetLine: !GetNumberOfConsoleInputEvents\n"); fflush(stdout); }
      Sleep(50); continue;
    }
    if (!events) { Sleep(20); continue; }
    INPUT_RECORD rec; DWORD got = 0;
    if (!ReadConsoleInputA(in, &rec, 1, &got) || !got || rec.EventType != KEY_EVENT || !rec.Event.KeyEvent.bKeyDown) continue;
    char c = rec.Event.KeyEvent.uChar.AsciiChar;
    if (c == '\r' || rec.Event.KeyEvent.wVirtualKeyCode == VK_RETURN) {
      line[n] = 0; n = 0;
      if (!line[0]) continue;
      char out[1024]; int quit = run(line, out, sizeof out);
      fputs(out, stdout); fflush(stdout);
      if (quit) return 0;
    } else if (c && n < (int)sizeof line - 1) line[n++] = c;
  }
}
