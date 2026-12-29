#!/usr/bin/env python3
"""Интеграционный тест bimu через pty."""
import os
import pty
import select
import sys
import time
import fcntl
import struct
import termios

BIN = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "target", "debug", "bimu")
TEST_FILE = "/tmp/opencode/bimu-test.txt"
CONFIG = "/tmp/opencode/bimu-config-test.lua"

os.makedirs("/tmp/opencode", exist_ok=True)


def spawn(path: str = None):
    pid, fd = pty.fork()
    if pid == 0:
        os.environ["TERM"] = "xterm-256color"
        # Тестируем цветную отрисовку: NO_COLOR в окружении отключает SGR-коды
        os.environ.pop("NO_COLOR", None)
        argv = [BIN, path] if path else [BIN]
        os.execv(BIN, argv)
    # Задаём размер терминала 80x24, иначе pty по умолчанию 0x0
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
    return pid, fd


def send(fd, data: str, delay: float = 0.15):
    time.sleep(delay)
    os.write(fd, data.encode())
    time.sleep(delay)


def read_out(fd, timeout: float = 0.4) -> str:
    buf = ""
    end = time.time() + timeout
    while time.time() < end:
        r, _, _ = select.select([fd], [], [], 0.05)
        if r:
            try:
                buf += os.read(fd, 65536).decode("utf-8", "replace")
            except OSError:
                break
    return buf


def reap(pid, fd, timeout: float = 3.0):
    """Дождаться выхода редактора; если не вышел — убить и вернуть ошибку."""
    time.sleep(0.3)
    read_out(fd, 0.2)
    end = time.time() + timeout
    while time.time() < end:
        try:
            p, _ = os.waitpid(pid, os.WNOHANG)
            if p != 0:
                os.close(fd)
                return
        except ChildProcessError:
            return
        time.sleep(0.1)
    os.kill(pid, 9)
    os.waitpid(pid, 0)
    os.close(fd)
    raise RuntimeError("редактор не завершился по Ctrl+Q")


# --- Тест 1: ввод, навигация, разрыв строки, сохранение ---
if os.path.exists(TEST_FILE):
    os.remove(TEST_FILE)
pid, fd = spawn(TEST_FILE)
out = read_out(fd, 0.5)

send(fd, "Привет, ")
send(fd, "мир!\r")
send(fd, "вторая строка")
send(fd, "\x1b[A")                      # Up
send(fd, "\x1b[H")                      # Home
send(fd, "\x1b[C\x1b[C\x1b[C")          # Right x3 -> "мир|!"
send(fd, "\r")                          # разрыв строки
send(fd, "вставлено")
send(fd, "\x13")                        # Ctrl+S
send(fd, "\x11")                        # Ctrl+Q (сохранено — выходим сразу)
reap(pid, fd)

with open(TEST_FILE, encoding="utf-8") as f:
    content = f.read()
expected = "При\nвставленовет, мир!\nвторая строка"
print("тест 1 файл:", repr(content))
assert content == expected, f"FAIL: ожидалось {expected!r}"
print("тест 1 OK: ввод/навигация/разрыв/сохранение")

# --- Тест 2: выход с несохранёнными изменениями, отказ от сохранения ---
with open(TEST_FILE, "w", encoding="utf-8") as f:
    f.write("исходник\n")
pid, fd = spawn(TEST_FILE)
read_out(fd, 0.5)
send(fd, "изменение")   # dirty
send(fd, "\x11")        # Ctrl+Q -> подтверждение
out = read_out(fd, 0.5)
assert "Несохранённые" in out, "FAIL: подтверждение не показано"
print("тест 2: подтверждение показано")
send(fd, "n")           # выйти без сохранения
reap(pid, fd)
with open(TEST_FILE, encoding="utf-8") as f:
    content = f.read()
assert content == "исходник\n", f"FAIL: файл изменён {content!r}"
print("тест 2 OK: выход без сохранения")

# --- Тест 3: Ctrl+K вырезать строку + Ctrl+U вставить (round-trip) ---
original = "первая\nвторая\nтретья\n"
with open(TEST_FILE, "w", encoding="utf-8") as f:
    f.write(original)
pid, fd = spawn(TEST_FILE)
read_out(fd, 0.5)
send(fd, "\x1b[B")      # Down -> строка 2 ("вторая")
send(fd, "\x0b")        # Ctrl+K — вырезать строку
send(fd, "\x15")        # Ctrl+U — вставить обратно
send(fd, "\x13")        # Ctrl+S
send(fd, "\x11")        # Ctrl+Q (не dirty? после вставки dirty — будет подтверждение)
out = read_out(fd, 0.5)
if "Несохранённые" in out:
    send(fd, "y")       # сохранить и выйти
reap(pid, fd)
with open(TEST_FILE, encoding="utf-8") as f:
    content = f.read()
assert content == original, f"FAIL: ожидалось {original!r}, получено {content!r}"
print("тест 3 OK: вырезание/вставка строки")

# --- Тест 4: поиск Ctrl+F ---
with open(TEST_FILE, "w", encoding="utf-8") as f:
    f.write("alpha\nbeta\ngamma\nbeta2\n")
pid, fd = spawn(TEST_FILE)
read_out(fd, 0.5)
send(fd, "\x06")        # Ctrl+F
send(fd, "beta")
send(fd, "\r")          # найти
out = read_out(fd, 0.5)
assert "найдено" in out, "FAIL: поиск не сработал"
print("тест 4 OK: поиск")
send(fd, "\x11")        # Ctrl+Q (не dirty)
reap(pid, fd)

# --- Тест 5: Lua-конфиг — кастомная привязка bimu.map ---
# Конфиг переназначает Ctrl+G (по умолчанию git-панель) на вырезание строки.
with open(CONFIG, "w", encoding="utf-8") as f:
    f.write('bimu.map("C-g", "cut_line")\nbimu.message("конфиг загружен")\n')
os.environ["BIMU_CONFIG"] = CONFIG
with open(TEST_FILE, "w", encoding="utf-8") as f:
    f.write("alpha\nbeta\n")
pid, fd = spawn(TEST_FILE)
out = read_out(fd, 0.6)
assert "конфиг загружен" in out, "FAIL: сообщение из конфига не показано"
print("тест 5: сообщение из конфига показано")
send(fd, "\x07")        # Ctrl+G — теперь cut_line (вырезать строку "alpha")
send(fd, "\x13")        # Ctrl+S
send(fd, "\x11")        # Ctrl+Q
out = read_out(fd, 0.5)
if "Несохранённые" in out:
    send(fd, "y")
reap(pid, fd)
with open(TEST_FILE, encoding="utf-8") as f:
    content = f.read()
assert content == "beta\n", f"FAIL: ожидалось 'beta\\n', получено {content!r}"
print("тест 5 OK: кастомная привязка из Lua-конфига")
del os.environ["BIMU_CONFIG"]

# --- Тест 6: git-панель (Ctrl+G по умолчанию) ---
import subprocess
import tempfile

repo = tempfile.mkdtemp(prefix="bimu-git-", dir="/tmp/opencode")
subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
subprocess.run(
    ["git", "-c", "user.name=t", "-c", "user.email=t@t",
     "commit", "--allow-empty", "-qm", "init"],
    cwd=repo, check=True,
)
git_file = os.path.join(repo, "note.txt")
with open(git_file, "w", encoding="utf-8") as f:
    f.write("hello\n")

pid, fd = spawn(git_file)
read_out(fd, 0.5)
send(fd, "\x07")        # Ctrl+G — открыть git-панель
out = read_out(fd, 0.6)
assert "репозиторий" in out, "FAIL: git-панель не открылась"
assert "коммит" in out, "FAIL: коммит не показан в панели"
assert "note.txt" in out, "FAIL: изменённый файл не показан в панели"
print("тест 6: git-панель открыта, коммит и файл видны")
send(fd, "\x1b")        # Esc — закрыть панель
read_out(fd, 0.3)
send(fd, "\x11")        # Ctrl+Q (не dirty)
reap(pid, fd)
print("тест 6 OK: git-панель")

# --- Тест 7: AI-панель с mock-сервером llama.cpp ---
import http.server
import threading
import json


class MockLLM(http.server.BaseHTTPRequestHandler):
    """Мини-сервер, совместимый с /v1/chat/completions."""

    def do_POST(self):
        length = int(self.headers.get("Content-Length", 0))
        body = json.loads(self.rfile.read(length))
        question = body["messages"][-1]["content"]
        resp = json.dumps({
            "choices": [{"message": {"role": "assistant",
                                     "content": f"эхо: {question}"}}]
        }).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(resp)))
        self.end_headers()
        self.wfile.write(resp)

    def log_message(self, *args):
        pass


server = http.server.HTTPServer(("127.0.0.1", 0), MockLLM)
port = server.server_address[1]
threading.Thread(target=server.serve_forever, daemon=True).start()

CONFIG_AI = "/tmp/opencode/bimu-ai-test.lua"
with open(CONFIG_AI, "w", encoding="utf-8") as f:
    f.write(f'bimu.set("ai.url", "http://127.0.0.1:{port}")\n')
os.environ["BIMU_CONFIG"] = CONFIG_AI

pid, fd = spawn()
read_out(fd, 0.4)
send(fd, "\x01")        # Ctrl+A — открыть AI-панель
read_out(fd, 0.3)
send(fd, "привет")      # вопрос
send(fd, "\r")          # Enter — отправить
out = read_out(fd, 2.0)  # ждём ответ из фонового потока
assert "эхо: привет" in out, "FAIL: ответ AI не появился в панели"
print("тест 7: ответ AI появился в панели")
send(fd, "\x1b")        # Esc — закрыть prompt и панель
read_out(fd, 0.3)
send(fd, "\x11")        # Ctrl+Q
reap(pid, fd)
server.shutdown()
del os.environ["BIMU_CONFIG"]
print("тест 7 OK: AI-панель (mock-сервер)")

# --- Тест 8: AI-панель при недоступном сервере — ошибка, а не падение ---
with open(CONFIG_AI, "w", encoding="utf-8") as f:
    f.write('bimu.set("ai.url", "http://127.0.0.1:1")\n')
os.environ["BIMU_CONFIG"] = CONFIG_AI

pid, fd = spawn()
read_out(fd, 0.4)
send(fd, "\x01")        # Ctrl+A
read_out(fd, 0.3)
send(fd, "тест")
send(fd, "\r")
out = read_out(fd, 2.0)
assert "ошибка" in out, "FAIL: ошибка соединения с AI не показана"
print("тест 8 OK: недоступный сервер — понятная ошибка")
send(fd, "\x1b")
read_out(fd, 0.3)
send(fd, "\x11")        # Ctrl+Q
reap(pid, fd)
del os.environ["BIMU_CONFIG"]

# --- Тест 9: командная палитра (Ctrl+P) ---
import tempfile

work = tempfile.mkdtemp(prefix="bimu-palette-", dir="/tmp/opencode")
with open(os.path.join(work, "alpha.txt"), "w", encoding="utf-8") as f:
    f.write("aaa\n")
with open(os.path.join(work, "beta.txt"), "w", encoding="utf-8") as f:
    f.write("bbb\n")

old_cwd = os.getcwd()
os.chdir(work)  # палитра берёт файлы из текущего каталога (вне git — обход)
os.environ.pop("BIMU_CONFIG", None)
try:
    pid, fd = spawn()
    read_out(fd, 0.5)
    send(fd, "\x10")    # Ctrl+P — открыть палитру
    out = read_out(fd, 0.5)
    assert "командная палитра" in out, "FAIL: палитра не открылась"
    assert "alpha.txt" in out and "beta.txt" in out, "FAIL: файлы не в списке"
    print("тест 9: палитра открыта, файлы видны")

    send(fd, "beta")    # fuzzy-фильтр по имени файла
    out = read_out(fd, 0.5)
    assert "beta.txt" in out, "FAIL: фильтр не нашёл beta.txt"
    send(fd, "\r")      # Enter — открыть выбранный файл
    out = read_out(fd, 0.5)
    assert "открыт" in out and "beta.txt" in out, "FAIL: файл не открылся"
    print("тест 9: файл открыт из палитры")

    send(fd, "\x10")    # Ctrl+P снова — на этот раз ищем команду
    send(fd, "сохр")
    out = read_out(fd, 0.5)
    assert "Ctrl+S" in out, "FAIL: команда с привязкой не найдена"
    send(fd, "\x1b")    # Esc — закрыть
    read_out(fd, 0.3)
    send(fd, "\x11")    # Ctrl+Q (не dirty — файл только открыт)
    reap(pid, fd)
    print("тест 9 OK: командная палитра (файлы + команды)")
finally:
    os.chdir(old_cwd)

# --- Тест 10: панель справки (F1) + подсказка в статус-строке ---
pid, fd = spawn()
out = read_out(fd, 0.5)
assert "F1: справка" in out, "FAIL: подсказка про справку не видна в статус-строке"
print("тест 10: подсказка «F1: справка» в статус-строке")

send(fd, "\x1b[11~")   # F1 (CSI 11~) — открыть панель справки
out = read_out(fd, 0.5)
assert "справка: сочетания клавиш" in out, "FAIL: панель справки не открылась"
assert "сохранить файл" in out, "FAIL: действия не видны в панели"
assert "Ctrl+S" in out, "FAIL: привязки клавиш не видны в панели"
print("тест 10: панель справки открыта, все привязки видны")

send(fd, "\x1b[11~")   # F1 снова — закрыть панель
read_out(fd, 0.3)      # слить старые кадры (отрисовка идёт каждый цикл)
out = read_out(fd, 0.4)
assert "справка: сочетания" not in out, "FAIL: панель не закрылась по F1"
assert "F1: справка" in out, "FAIL: подсказка не вернулась после закрытия"
print("тест 10: панель закрыта, подсказка снова видна")

send(fd, "\x11")       # Ctrl+Q (не dirty)
reap(pid, fd)
print("тест 10 OK: панель справки (F1)")

# --- Тест 11: отмена/повтор (Ctrl+Z / Ctrl+Y) ---
with open(TEST_FILE, "w", encoding="utf-8") as f:
    f.write("abc\n")
pid, fd = spawn(TEST_FILE)
read_out(fd, 0.5)
send(fd, "\x1b[B")     # Down -> вторая (пустая) строка
send(fd, "123")        # три отдельных изменения — три шага отмены
out = read_out(fd, 0.4)
assert "123" in out, "FAIL: ввод не появился"
print("тест 11: ввод сделан")

for _ in range(3):
    send(fd, "\x1a")   # Ctrl+Z x3 — отменить все три символа
read_out(fd, 0.3)      # слить старые кадры (отрисовка идёт каждый цикл)
out = read_out(fd, 0.4)
assert "123" not in out, "FAIL: отмена не вернула текст"
assert "отменено" in out, "FAIL: сообщение об отмене не показано"
print("тест 11: отменено (Ctrl+Z x3)")

for _ in range(3):
    send(fd, "\x19")   # Ctrl+Y x3 — повторить
read_out(fd, 0.3)
out = read_out(fd, 0.4)
assert "123" in out, "FAIL: повтор не вернул текст"
assert "повторено" in out, "FAIL: сообщение о повторе не показано"
print("тест 11: повторено (Ctrl+Y x3)")

send(fd, "\x11")       # Ctrl+Q — буфер dirty (текст изменён), будет подтверждение
out = read_out(fd, 0.5)
assert "Несохранённые" in out, "FAIL: подтверждение не показано"
send(fd, "n")          # выйти без сохранения
reap(pid, fd)
with open(TEST_FILE, encoding="utf-8") as f:
    content = f.read()
assert content == "abc\n", f"FAIL: файл изменён {content!r}"
print("тест 11 OK: отмена/повтор (Ctrl+Z / Ctrl+Y)")

# --- Тест 12: подсветка совпадений поиска (Ctrl+F) ---
with open(TEST_FILE, "w", encoding="utf-8") as f:
    f.write("foo bar foo\nbaz foo\n")
pid, fd = spawn(TEST_FILE)
read_out(fd, 0.5)
out = read_out(fd, 0.4)
# До поиска подсветки нет: жёлтый фон — это SGR «48;5;11»
assert "48;5;11" not in out, "FAIL: подсветка есть до поиска"
print("тест 12: до поиска подсветки нет")

send(fd, "\x06")        # Ctrl+F
send(fd, "foo")
send(fd, "\r")          # найти
read_out(fd, 0.3)
out = read_out(fd, 0.4)
assert "найдено" in out, "FAIL: поиск не сработал"
assert "48;5;11" in out, "FAIL: совпадения поиска не подсвечены"
print("тест 12: совпадения поиска подсвечены")

send(fd, "\x11")        # Ctrl+Q (не dirty)
reap(pid, fd)
print("тест 12 OK: подсветка совпадений поиска")

# --- Тест 13: подсветка синтаксиса по расширению файла ---
RS_FILE = "/tmp/opencode/bimu-syntax.rs"
TXT_FILE = "/tmp/opencode/bimu-syntax.txt"
with open(RS_FILE, "w", encoding="utf-8") as f:
    f.write("let x = 42; // комментарий\n")
pid, fd = spawn(RS_FILE)
read_out(fd, 0.5)
out = read_out(fd, 0.4)
# Ключевое слово — пурпурный (38;5;176), число — песочный (38;5;179),
# комментарий — серый (38;5;244)
assert "38;5;176" in out, "FAIL: ключевое слово не подсвечено"
assert "38;5;179" in out, "FAIL: число не подсвечено"
assert "38;5;244" in out, "FAIL: комментарий не подсвечен"
print("тест 13: rust-подсветка (ключевое слово / число / комментарий)")
send(fd, "\x11")
reap(pid, fd)

# Тот же текст в .txt: подсветки нет
with open(TXT_FILE, "w", encoding="utf-8") as f:
    f.write("let x = 42; // комментарий\n")
pid, fd = spawn(TXT_FILE)
read_out(fd, 0.5)
out = read_out(fd, 0.4)
assert "38;5;176" not in out, "FAIL: .txt-файл подсвечен как код"
print("тест 13: .txt без подсветки")
send(fd, "\x11")
reap(pid, fd)
print("тест 13 OK: подсветка синтаксиса")

# --- Тест 14: мягкий перенос строк (F2) ---
WRAP_FILE = "/tmp/opencode/bimu-wrap.txt"
long_line = "A" * 70 + "|" + "B" * 29  # 100 символов
with open(WRAP_FILE, "w", encoding="utf-8") as f:
    f.write(long_line + "\nsecond\nthird\n")
pid, fd = spawn(WRAP_FILE)
read_out(fd, 0.5)
out = read_out(fd, 0.4)
# Без переноса виден только первый кусок строки (77 символов = 70 A + | + 6 B),
# так что цепочки из 22 B в выводе нет
assert "B" * 22 not in out, "FAIL: перенос включён до F2"
print("тест 14: без переноса строка не рвётся")

send(fd, "\x1b[12~")  # F2
read_out(fd, 0.3)
out = read_out(fd, 0.4)
assert "перенос строк: включён" in out, "FAIL: нет сообщения после F2"
# С переносом вторая display-строка = 23 символа B
assert "B" * 22 in out, "FAIL: строка не перенесена"
print("тест 14: строка перенесена (F2)")

# Навигация по display-строкам: два Down -> логическая строка 2 (не 3)
send(fd, "\x1b[B")
send(fd, "\x1b[B")
read_out(fd, 0.3)
out = read_out(fd, 0.4)
assert "стр 2, кол 1" in out, "FAIL: Down не идёт по display-строкам"
print("тест 14: Down ходит по display-строкам")

send(fd, "\x1b[12~")  # F2 — выключить
read_out(fd, 0.3)
out = read_out(fd, 0.4)
assert "перенос строк: выключен" in out, "FAIL: нет сообщения после второго F2"
send(fd, "\x11")
reap(pid, fd)
print("тест 14 OK: мягкий перенос строк (F2)")

# --- Тест 15: выделение и копирование (Shift+стрелки, мышь, OSC 52) ---
SEL_FILE = "/tmp/opencode/bimu-sel.txt"
with open(SEL_FILE, "w", encoding="utf-8") as f:
    f.write("aaa\nbbb\nccc\n")
pid, fd = spawn(SEL_FILE)
out = read_out(fd, 0.5)
print("тест 15: выделение и копирование")

# Shift+Down: выделить первую строку вместе с переводом («aaa\n»)
send(fd, "\x1b[1;2B")
read_out(fd, 0.3)      # слить старые кадры (отрисовка идёт каждый цикл)
out = read_out(fd, 0.4)
# ВНИМАНИЕ: \x1b[7m есть в каждом кадре (статус-строка инверсная),
# поэтому выделяемся по статусу и по OSC 52, а не по инверсии
assert "выделено: 4 симв" in out, "FAIL: Shift+Down не выделил строку"
print("тест 15: Shift+Down выделил строку (статус «выделено»)")

# Ctrl+C: копирование — OSC 52 с base64 текста выделения.
# OSC приходит один раз (на следующей итерации цикла), поэтому читаем
# одним окном: два окна подряд — и первое могло бы проглотить OSC.
send(fd, "\x03")
out = read_out(fd, 0.7)
assert "\x1b]52;c;YWFhCg==\x07" in out, "FAIL: OSC 52 с выделением не отправлен"
assert "скопировано" in out, "FAIL: нет сообщения о копировании"
print("тест 15: Ctrl+C скопировал выделение (OSC 52)")

# Esc: снять выделение
send(fd, "\x1b")
out = read_out(fd, 0.5)
assert "выделение снято" in out, "FAIL: Esc не снял выделение"
print("тест 15: Esc снял выделение")

# Мышь: ЛКМ на строке 0 колонке 0, перетянуть до строки 2 колонки 0
# -> выделение «aaa\nbbb\n». Файл из 4 строк, нумерация 2 колонки,
# content_x = 3: экранная колонка 3 (0-based) = колонка 0 текста.
send(fd, "\x1b[<0;4;1M")    # press ЛКМ: экран (4,1) 1-based -> (3,0) 0-based
send(fd, "\x1b[<32;4;3M")   # drag -> (3,2) -> строка 2, колонка 0
send(fd, "\x1b[<0;4;3m")    # release
out = read_out(fd, 0.5)
assert "выделено: 8 симв" in out, "FAIL: мышью не выделилось"
send(fd, "\x03")            # Ctrl+C — копировать
out = read_out(fd, 0.7)
assert "\x1b]52;c;YWFhCmJiYgo=\x07" in out, "FAIL: OSC 52 с мышечным выделением не отправлен"
print("тест 15: мышь выделила, Ctrl+C скопировал")

# Backspace удаляет выделение; Ctrl+S сохраняет результат
send(fd, "\x7f")
send(fd, "\x13")
read_out(fd, 0.5)
with open(SEL_FILE, encoding="utf-8") as f:
    content = f.read()
assert content == "ccc\n", f"FAIL: выделение не удалено {content!r}"
print("тест 15: Backspace удалил выделение")

send(fd, "\x11")
reap(pid, fd)
print("тест 15 OK: выделение и копирование")

# --- Тест 16: большой файл открывается через mmap (>8 МиБ) ---
BIG_FILE = "/tmp/opencode/bimu-big.txt"
if not os.path.exists(BIG_FILE) or os.path.getsize(BIG_FILE) < 9 * 1024 * 1024:
    line = "0123456789" * 10 + "\n"   # 101 байт
    chunk = line * 1000               # 101 КБ
    with open(BIG_FILE, "w", encoding="utf-8") as f:
        f.write("MAGICAL-FIRST-LINE\n")
        for _ in range(84):           # ~8.5 МиБ, 84 тысячи строк
            f.write(chunk)
pid, fd = spawn(BIG_FILE)
out = read_out(fd, 3.0)               # загрузка ~84 тыс. строк занимает время
assert "открыт:" in out, "FAIL: большой файл не открылся"
assert "MAGICAL-FIRST-LINE" in out, "FAIL: первая строка большого файла не отрисована"
send(fd, "\x11")                      # Ctrl+Q — не dirty, выходим сразу
reap(pid, fd)
print("тест 16 OK: большой файл открыт (mmap)")

# --- Тест 17: каталог аргументом (палитра ищет файлы оттуда) ---
DIR_FILE = "/tmp/opencode/bimu-dir-test"
os.makedirs(DIR_FILE, exist_ok=True)
with open(os.path.join(DIR_FILE, "alpha.txt"), "w", encoding="utf-8") as f:
    f.write("x\n")
with open(os.path.join(DIR_FILE, "beta.txt"), "w", encoding="utf-8") as f:
    f.write("y\n")
pid, fd = spawn(DIR_FILE)
out = read_out(fd, 0.5)
assert "каталог:" in out, "FAIL: каталог-аргумент не распознан"
print("тест 17: каталог-аргумент распознан")

send(fd, "\x10")        # Ctrl+P — палитра
send(fd, "alpha")
out = read_out(fd, 0.5)
assert "alpha.txt" in out, "FAIL: палитра не нашла файл из каталога-аргумента"
send(fd, "\x1b")        # Esc — закрыть палитру
read_out(fd, 0.3)
send(fd, "\x11")        # Ctrl+Q — не dirty
reap(pid, fd)
print("тест 17 OK: каталог аргументом (палитра от него)")

print("\nВСЕ ТЕСТЫ ПРОЙДЕНЫ")