"""Streams N lines of fake build output (some with ANSI colour) and exits."""
import sys

n = int(sys.argv[1]) if len(sys.argv) > 1 else 20000
out = sys.stdout
for i in range(1, n + 1):
    if i % 7 == 0:
        out.write("\x1b[33mwarn\x1b[0m  line %06d  some/module/path/file_%d.ts:%d  deprecated api usage detected\n" % (i, i % 97, i % 400))
    else:
        out.write("\x1b[32minfo\x1b[0m  line %06d  compiled chunk-%d.js (%d kB) in %d ms\n" % (i, i % 53, i % 900, i % 70))
    if i % 200 == 0:
        out.flush()
out.write("DONE %d\n" % n)
out.flush()
