# Host build of the portable firmware core (no ESP-IDF). The ESP32-S3 build is in main/ and needs ESP-IDF.
CC ?= cc
CFLAGS ?= -std=c11 -Wall -Wextra -Wpedantic -Werror -O2 -fsanitize=address,undefined

test: build/test_core
	cd . && ./build/test_core

build/test_core: tests/test_core.c core/fw_core.c core/fw_runner.c core/fw_text.c core/kana_font.h core/assets_gen.c core/fw_core.h core/fw_runner.h core/assets_gen.h tests/golden_cases.h tests/runner_golden.txt
	@mkdir -p build
	$(CC) $(CFLAGS) -o $@ tests/test_core.c core/fw_core.c core/fw_runner.c core/fw_text.c core/assets_gen.c

assets:
	node ../tools/gen-sprites.mjs && node ../tools/gen-firmware-assets.mjs

clean:
	rm -rf build
.PHONY: test assets clean
