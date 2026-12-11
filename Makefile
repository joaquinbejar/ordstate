SHELL := /bin/bash
UNAME_S := $(shell uname -s)

CARGO ?= cargo
CBINDGEN ?= cbindgen
CC ?= clang
CXX ?= clang++
MSRV ?= 1.90.0

FFI_CRATE := ordstate-ffi
FFI_HEADER := $(FFI_CRATE)/include/ordstate.h
FFI_LIB := target/debug/libordstate.a
C_TEST_BIN := target/c_test_smoke
CPP_TEST_BIN := target/cpp_test_smoke

ifeq ($(UNAME_S),Linux)
	FFI_LINK_FLAGS := -lpthread -ldl -lm
else
	FFI_LINK_FLAGS :=
endif

.PHONY: fmt clippy test release header-gen header-check transitions-gen transitions-check \
        c-test cpp-test go-test miri msrv feature-matrix hygiene bench pre-push

fmt:
	$(CARGO) fmt --all --check

clippy:
	$(CARGO) clippy --all-targets --all-features --workspace -- -D warnings

test:
	$(CARGO) test --all-features --workspace

release:
	$(CARGO) build --release --workspace

header-gen:
	$(CBINDGEN) --config $(FFI_CRATE)/cbindgen.toml --crate $(FFI_CRATE) --output $(FFI_HEADER)

header-check:
	@tmp=$$(mktemp); \
	trap 'rm -f "$$tmp"' EXIT; \
	$(CBINDGEN) --config $(FFI_CRATE)/cbindgen.toml --crate $(FFI_CRATE) --output "$$tmp"; \
	diff -u $(FFI_HEADER) "$$tmp"

transitions-gen:
	ORDSTATE_UPDATE_TRANSITIONS=1 $(CARGO) test -p ordstate-core --test transition_tables -- --exact transition_tables_match_docs

transitions-check:
	$(CARGO) test -p ordstate-core --test transition_tables -- --exact transition_tables_match_docs

c-test:
	$(CARGO) build -p $(FFI_CRATE)
	$(CC) -std=c11 -Wall -Wextra -Werror -fsanitize=address,undefined \
		-I$(FFI_CRATE)/include \
		$(FFI_CRATE)/tests/c/test_layout_canaries.c \
		-o target/c_test_layout_canaries
	target/c_test_layout_canaries
	$(CC) -std=c11 -Wall -Wextra -Werror -fsanitize=address,undefined \
		-I$(FFI_CRATE)/include \
		$(FFI_CRATE)/tests/c/test_smoke.c \
		$(FFI_LIB) $(FFI_LINK_FLAGS) -o $(C_TEST_BIN)
	$(C_TEST_BIN)
	$(CC) -std=c11 -Wall -Wextra -Werror -fsanitize=address,undefined \
		-I$(FFI_CRATE)/include \
		$(FFI_CRATE)/tests/c/test_all_symbols.c \
		$(FFI_LIB) $(FFI_LINK_FLAGS) -o target/c_test_all_symbols
	target/c_test_all_symbols
ifeq ($(UNAME_S),Darwin)
	ln -sf libordstate.dylib target/debug/libordstate.1.dylib
else ifeq ($(UNAME_S),Linux)
	ln -sf libordstate.so target/debug/libordstate.so.1
endif
	$(CC) -std=c11 -Wall -Wextra -Werror -fsanitize=address,undefined \
		-I$(FFI_CRATE)/include \
		$(FFI_CRATE)/tests/c/test_smoke.c \
		-Ltarget/debug -Wl,-rpath,target/debug -lordstate $(FFI_LINK_FLAGS) -o target/c_test_smoke_shared
	target/c_test_smoke_shared

cpp-test:
	$(CARGO) build -p $(FFI_CRATE)
	$(CXX) -std=c++20 -Wall -Wextra -Wpedantic -Werror -fsanitize=address,undefined \
		-I$(FFI_CRATE)/include -Iordstate-cpp/include \
		ordstate-cpp/tests/test_smoke.cpp \
		$(FFI_LIB) $(FFI_LINK_FLAGS) -o $(CPP_TEST_BIN)
	$(CPP_TEST_BIN)

go-test:
	$(CARGO) build -p $(FFI_CRATE)
	cd $(FFI_CRATE)/tests/go && go test -v -race ./...

miri:
	$(CARGO) +nightly miri test -p $(FFI_CRATE)

msrv:
	$(CARGO) +$(MSRV) check --workspace

feature-matrix:
	$(CARGO) clippy -p ordstate-core --no-default-features -- -D warnings
	$(CARGO) clippy -p ordstate-core --no-default-features --features venue -- -D warnings
	$(CARGO) clippy -p ordstate-core --no-default-features --features client -- -D warnings

hygiene:
	bash scripts/check_public_hygiene.sh --local

bench:
	$(CARGO) bench --workspace --no-run

pre-push: fmt clippy test release header-check transitions-check c-test cpp-test miri hygiene
