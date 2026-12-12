.PHONY: all build test develop clean \
	build-docutilsrs build-pygmentsrs build-sphinxdocrs build-mathrenderrs build-myst-md-rs \
	test-cargo test-cargo-docutilsrs test-cargo-pygmentsrs test-cargo-jinja2rs test-cargo-rdfhdt test-cargo-rdfhdt-coverage test-cargo-sphinxdocrs \
	test-cargo-mathrenderrs test-cargo-myst-md-rs test-cargo-pygmentsrs-coverage \
	test-coverage-pygmentsrs coverage-pygmentsrs \
	develop-docutilsrs develop-pygmentsrs develop-sphinxdocrs develop-myst-md-rs \
	parity \
	test2 test3 \
	nextest nextest-coverage install-nextest-deps

REPO_ROOT := $(dir $(abspath $(lastword $(MAKEFILE_LIST))))
TEST_CARGO_CMD ?= $(MAKE) -C "$(REPO_ROOT)" test-cargo
TEST_PYTHON_CMD ?= $(MAKE) -C "$(REPO_ROOT)" test-python
TEST2_CARGO_CMD ?= CARGO_TERM_COLOR=always FORCE_COLOR=1 $(TEST_CARGO_CMD)
TEST2_PYTHON_CMD ?= CARGO_TERM_COLOR=always FORCE_COLOR=1 PYTEST_ADDOPTS=--color=yes $(TEST_PYTHON_CMD)

all: build

# ========== BUILD ==========
build: build-all

build-all: build-all-cargo build-all-python

build-all-cargo:
	cargo build

build-each: build-mathrenderrs build-pygmentsrs build-docutilsrs build-myst-md-rs build-rdfhdt build-sphinxdocrs

build-rdfhdt:
	cargo build -p rdfhdt

build-mathrenderrs:
	cd src/mathrenderrs && cargo build

build-pygmentsrs:
	cd src/pygmentsrs && cargo build

build-docutilsrs:
	cd src/docutilsrs && cargo build

build-myst-md-rs:
	cd src/myst-md-rs && cargo build

build-sphinxdocrs:
	cd src/sphinxdocrs && cargo build

build-all-python:
	echo "#TODO"

# ========== TEST ==========
test:
	@set -o pipefail; \
	{ \
		$(MAKE) -C "$(REPO_ROOT)" test-cargo; \
		$(MAKE) -C "$(REPO_ROOT)" test-python; \
	} 2>&1 | tee build.log

test2:
	@bash -c 'set -o pipefail; set -x; \
	{ \
		$(TEST2_CARGO_CMD); \
		$(TEST2_PYTHON_CMD); \
	} 2>&1 | tee build.log.ansi; \
	sed -E '"'"'s/\x1B\[[0-9;]*[[:alpha:]]//g'"'"' build.log.ansi > build.log && \
	rm -f build.log.ansi'

test3:
	@bash -lc 'set -o pipefail; set -x; { $(TEST2_CARGO_CMD); $(TEST2_PYTHON_CMD); } 2>&1 | tee >(sed -E "s/\x1B\[[0-9;]*[[:alpha:]]//g" > build.log)'

test4:
	./shellwrap.sh -c "$(MAKE) test-cargo test-python"

test-python-colors:
	./shellwrap.sh -c "$(MAKE) test-python"

test-cargo: test-cargo-mathrenderrs test-cargo-pygmentsrs test-cargo-docutilsrs \
	test-cargo-jinja2rs test-cargo-myst-md-rs test-cargo-rdfhdt test-cargo-sphinxdocrs

test-cargo-mathrenderrs:
	cd src/mathrenderrs && cargo test

test-cargo-pygmentsrs:
	cd src/pygmentsrs && cargo test

test-cargo-jinja2rs:
	cd src/jinja2rs && cargo test --features sandbox,seccomp,resource-limits,python-callable-warnings



install-cargo-llvm-cov:
	rustup component add llvm-tools-preview --toolchain nightly-x86_64-unknown-linux-gnu

PYGMENTS_CARGO_OPTS=--ignore-filename-regex "src/lexers/generated"

test-cargo-pygmentsrs-coverage:
	@echo "=== Running pygmentsrs tests with LLVM coverage (branch + line) ==="
	mkdir -p build/tests/pygmentsrs/coverage-report
	cd src/pygmentsrs && \
	cargo +nightly llvm-cov --branch --html --output-dir ../../build/tests/pygmentsrs/coverage-report --show-missing-lines $(PYGMENTS_CARGO_OPTS) 2>&1 | tee ../../build/tests/pygmentsrs/llvm-cov.log
	echo "✅ Coverage report generated: build/tests/pygmentsrs/coverage-report/index.html"

test-coverage-pygmentsrs: test-cargo-pygmentsrs-coverage
	@echo "=== LLVM Coverage Report Summary ===" && \
	echo && \
	echo "📊 Coverage Statistics:" && \
	( grep -E "coverage:|Covered|Missing" build/tests/pygmentsrs/llvm-cov.log | head -20 || echo "(detailed stats in HTML report)" ) && \
	echo && \
	echo "📁 Coverage Files:" && \
	ls -lh build/tests/pygmentsrs/coverage-report/ 2>/dev/null | tail -10 && \
	echo && \
	echo "🌐 Open HTML report:" && \
	echo "   build/tests/pygmentsrs/coverage-report/index.html" && \
	echo && \
	echo "📄 Full logs:" && \
	ls -lh build/tests/pygmentsrs/

coverage-pygmentsrs:
	@COVERAGE_DIR="build/tests/pygmentsrs" && \
	echo "=== Generating pygmentsrs branch coverage report ===" && \
	mkdir -p "$$COVERAGE_DIR/coverage-report" && \
	cd src/pygmentsrs && \
	echo "Instrumenting with LLVM profiling..." && \
	cargo llvm-cov --html --output-dir ../../$$COVERAGE_DIR/coverage-report --show-missing-lines --text 2>&1 | tee "../../$$COVERAGE_DIR/coverage-text.txt" && \
	echo && \
	echo "📄 Text coverage report saved to $$COVERAGE_DIR/coverage-text.txt" && \
	echo "🌐 HTML coverage report saved to $$COVERAGE_DIR/coverage-report/" && \
	echo && \
	echo "📊 Missing Lines Summary:" && \
	( grep -A 5 "Missing" ../../$$COVERAGE_DIR/coverage-text.txt | head -20 || echo "(see HTML report for details)" )

test-cargo-docutilsrs:
	cd src/docutilsrs && cargo test

test-cargo-myst-md-rs:
	cd src/myst-md-rs && cargo test

test-cargo-rdfhdt:
	cargo test -p rdfhdt

test-cargo-rdfhdt-coverage:
	cargo llvm-cov -p rdfhdt --lib --tests --text

test-cargo-sphinxdocrs:
	cd src/sphinxdocrs && cargo test

parity:
	cd "$(REPO_ROOT)" && cargo test -p sphinxdocrs --features test-parity --test parity
	cd "$(REPO_ROOT)" && cargo test -p sphinxdocrs --features test-build-extdocs --test otherdocs

out_dir=.
test-python:
	cd src && set -o pipefail && .venv/bin/pytest -ra --cov-branch --cov=docutilsrs/python --cov=sphinxdocrs/python --cov-report=term-missing:skip-covered --cov-report=markdown:"${out_dir}/coverage.md" --cov-report=xml:"${out_dir}/cov.xml" --junitxml="${out_dir}/pytest-results.xml" tests/
	test -f "${out_dir}/src/pytest-results.xml"
	test -f "${out_dir}/src/coverage.md"
	test -f "${out_dir}/src/cov.xml"

# ========== NEXTEST ==========
# Run the workspace test suite with cargo-nextest.
#
# One-time setup (downloads all required tools and components once):
#   make install-nextest-deps
#
# After that, subsequent runs use only cached local binaries — no network.
#
# Logs are written to reports/<ISO-timestamp>/ AND printed to the terminal.
# Override the nextest profile with NEXTEST_PROFILE=ci (default: default).
#
# NIGHTLY_TOOLCHAIN: pin to a specific date to skip the per-run channel-sync
# check that rustup performs for an unqualified `+nightly` invocation.
# Example:  make nextest-coverage NIGHTLY_TOOLCHAIN=nightly-2026-07-02

NEXTEST_PROFILE    ?= default
NIGHTLY_TOOLCHAIN  ?= nightly

# Install cargo-nextest, cargo-llvm-cov, and the llvm-tools rustup component
# needed by llvm-cov. Run this once; subsequent invocations are no-ops if
# the binaries/components are already present.
install-nextest-deps:
	cargo install cargo-nextest --locked
	cargo install cargo-llvm-cov --locked
	rustup toolchain install $(NIGHTLY_TOOLCHAIN)
	rustup component add llvm-tools --toolchain $(NIGHTLY_TOOLCHAIN)


nextest:
	@set -o pipefail; \
	REPORT_DIR="reports/$$(date -Is)" && \
	mkdir -p "$$REPORT_DIR" && \
	echo "=== cargo nextest run → $$REPORT_DIR/nextest.log ===" && \
	cargo nextest run --workspace --profile $(NEXTEST_PROFILE) \
		2>&1 | tee "$$REPORT_DIR/nextest.log"

# Run with LLVM coverage instrumentation via cargo-llvm-cov + nextest.
# Run `make install-nextest-deps` once before using this target.
#
# Pin to a specific nightly date to avoid the per-run channel-sync check:
#   make nextest-coverage NIGHTLY_TOOLCHAIN=nightly-2026-07-02
#
# Outputs per run directory:
#   nextest-coverage.log  — full terminal transcript
#   html/index.html       — browsable branch+line coverage report
#   lcov.info             — LCOV data for editor integrations
nextest-coverage:
	@set -o pipefail; \
	REPORT_DIR="reports/$$(date -Is)" && \
	mkdir -p "$$REPORT_DIR" && \
	echo "=== cargo llvm-cov nextest (+$(NIGHTLY_TOOLCHAIN)) → $$REPORT_DIR ===" && \
	cargo +$(NIGHTLY_TOOLCHAIN) llvm-cov nextest --workspace --branch \
		--lcov --output-path "$$REPORT_DIR/lcov.info" \
		2>&1 | tee "$$REPORT_DIR/nextest-coverage.log" && \
	echo "Coverage report: $$REPORT_DIR/html/index.html"


#@# --html --output-dir "$$REPORT_DIR/html"


# ========== DEVELOP (maturin) ==========
develop: develop-pygmentsrs develop-docutilsrs develop-myst-md-rs develop-sphinxdocrs

develop-pygmentsrs:
	cd src && .venv/bin/maturin develop --manifest-path pygmentsrs/Cargo.toml --release

develop-docutilsrs:
	cd src && .venv/bin/maturin develop --manifest-path docutilsrs/Cargo.toml --release

develop-myst-md-rs:
	cd src && .venv/bin/maturin develop --manifest-path myst-md-rs/Cargo.toml --release

develop-sphinxdocrs:
	cd src && .venv/bin/maturin develop --manifest-path sphinxdocrs/Cargo.toml --release

# ========== TODO  ==========
test-all: \
	test-rst2html-build-docs-docutils-readme \
	test-rst2html5-build-docs-docutils-readme \
		$(TEST_CARGO_CMD); \
		$(TEST_PYTHON_CMD); \

SPHINXRS_OUTPUT ?= ${PWD}/build/tests/sphinxdocrs
DOCUTILSRS_OUTPUT ?= ${PWD}/build/tests/docutilsrs

test-sphinxdocrs-build-docs-sphinx:
		$(TEST2_CARGO_CMD); \
		$(TEST2_PYTHON_CMD); \
	cd src/sphinxdocrs; time cargo run -q -p sphinxdocrs --bin \
		sphinx-build-rs -- ../sphinx/doc "${SPHINXRS_OUTPUT}" 2>&1 \
		| tee "${SPHINXRS_OUTPUT}"/sphinx-build.log.txt
	test -d "${SPHINXRS_OUTPUT}"
	test -e "${SPHINXRS_OUTPUT}"/index.html
	@bash -lc 'set -o pipefail; set -x; { $(TEST2_CARGO_CMD); $(TEST2_PYTHON_CMD); } 2>&1 | tee >(sed -E "s/\x1B\[[0-9;]*[[:alpha:]]//g" > build.log)'

test-rst2html-build-docs-docutils-readme: 
	mkdir -p "${DOCUTILSRS_OUTPUT}"
	set -x; \
	cd src/docutilsrs; time cargo run -q -p docutilsrs --bin \
		rst2html-rs -- ../docutils/docutils/README.rst "${DOCUTILSRS_OUTPUT}/"README.rst2html.html
	test -d "${DOCUTILSRS_OUTPUT}"
	test -e "${DOCUTILSRS_OUTPUT}"/README.rst2html.html

test-rst2html5-build-docs-docutils-readme: 
	mkdir -p "${DOCUTILSRS_OUTPUT}"
	set -x; \
	cd src/docutilsrs; time cargo run -q -p docutilsrs --bin \
		rst2html5-rs -- ../docutils/docutils/README.rst "${DOCUTILSRS_OUTPUT}/"README.rst2html5.html
	test -e "${DOCUTILSRS_OUTPUT}"/README.rst2html5.html

# ========== MATH DEMO ==========
# Demonstrate end-to-end math rendering: RaTeX is the default backend
# for docutilsrs, myst-md-rs, and sphinxdocrs; sphinxdocrs also reads
# `mathjax_path` / `imgmath_*` from a sphinx `conf.py`.
#
# Each example takes a sphinx-build-style `-o OUTDIR` flag. Override
# `MATH_DEMO_OUT` on the make command line to change the build path:
#
#   make demo-math MATH_DEMO_OUT=/tmp/math-demo
#
# Default output tree (per ${PWD} at make invocation):
#
#   ${PWD}/build/tests/math-demo/
#   ├── mathrenderrs/   backends.html, test.log.txt
#   ├── docutilsrs/     input.rst, output.html, output.pseudoxml
#   ├── myst-md-rs/     input.md, ratex.html, mathjax.html, imgmath.html
#   └── sphinxdocrs/    {mathjax,imgmath,ratex}/conf.py + report.txt

MATH_DEMO_OUT      ?= ${PWD}/build/tests/math-demo
MATH_DEMO_DOCUTILS ?= $(MATH_DEMO_OUT)/docutilsrs
MATH_DEMO_MYST     ?= $(MATH_DEMO_OUT)/myst-md-rs
MATH_DEMO_SPHINX   ?= $(MATH_DEMO_OUT)/sphinxdocrs
MATH_DEMO_RATEX    ?= $(MATH_DEMO_OUT)/mathrenderrs

.PHONY: demo-math demo-math-docutils demo-math-myst demo-math-sphinx \
	demo-math-mathrenderrs demo-math-fetch-mathjax

demo-math: demo-math-mathrenderrs demo-math-docutils demo-math-sphinx \
	demo-math-fetch-mathjax demo-math-myst
	@echo "=== math demos written to $(MATH_DEMO_OUT) ==="
	@ls -1 $(MATH_DEMO_OUT)/*/

# --- mathrenderrs: backend matrix (Ratex / MathJax / ImgMath) -------
demo-math-mathrenderrs:
	mkdir -p "$(MATH_DEMO_RATEX)"
	cd src && cargo test -p mathrenderrs -- --nocapture 2>&1 \
		| tee "$(MATH_DEMO_RATEX)"/test.log.txt
	cd src && cargo run -q --example backend_matrix -p mathrenderrs -- \
		-o "$(MATH_DEMO_RATEX)"
	@test -e "$(MATH_DEMO_RATEX)"/backends.html
	@echo "  -> $(MATH_DEMO_RATEX)/"

# --- docutilsrs: .. math:: directive + :math: role through rst2html5 -
demo-math-docutils:
	mkdir -p "$(MATH_DEMO_DOCUTILS)"
	printf '%s\n' \
		'Math demo' \
		'=========' \
		'' \
		'Inline: :math:`E = mc^2` in a paragraph.' \
		'' \
		'.. math::' \
		'' \
		'   \int_0^1 x^2 \, dx = \frac{1}{3}' \
		'' \
		> "$(MATH_DEMO_DOCUTILS)"/input.rst
	cd src/docutilsrs && cargo run -q -p docutilsrs --example math_demo -- \
		-o "$(MATH_DEMO_DOCUTILS)" \
		"$(MATH_DEMO_DOCUTILS)"/input.rst
	@grep -q 'data-renderer="ratex"' "$(MATH_DEMO_DOCUTILS)"/output.html \
		&& echo "  -> RaTeX SVG embedded in $(MATH_DEMO_DOCUTILS)/output.html" \
		|| (echo "FAIL: no RaTeX output" && exit 1)
	@grep -q '<math' "$(MATH_DEMO_DOCUTILS)"/output.pseudoxml \
		&& echo "  -> <math>/<math_block> in $(MATH_DEMO_DOCUTILS)/output.pseudoxml"

# --- myst-md-rs: $…$ inline, $$…$$ display, ```math fenced ----------
# NOTE: literal `$` in a Make recipe must be doubled (`$$`), and a
# literal `$$` must be quadrupled (`$$$$`); otherwise Make expands
# `$E` -> empty and `$$` -> `$` before printf ever runs, which
# silently strips the dollar-math delimiters from the fixture.
demo-math-myst:
	mkdir -p "$(MATH_DEMO_MYST)"
	printf '%s\n' \
		'# Math demo' \
		'' \
		'Inline math: $$E = mc^2$$.' \
		'' \
		'Display math:' \
		'' \
		'$$$$' \
		'\int_0^1 x^2 \, dx = \frac{1}{3}' \
		'$$$$' \
		'' \
		'Fenced math block:' \
		'' \
		'```math' \
		'a^2 + b^2 = c^2' \
		'```' \
		'' \
		> "$(MATH_DEMO_MYST)"/input.md
	MATHJAX_SRC=$$(awk -F'"' '/"url"/{print $$4; exit}' \
		"$(MATH_DEMO_SPHINX)"/mathjax.mathjax.json 2>/dev/null) ; \
	MATHJAX_SRI=$$(awk -F'"' '/"integrity"/{print $$4; exit}' \
		"$(MATH_DEMO_SPHINX)"/mathjax.mathjax.json 2>/dev/null) ; \
	EXTRA= ; \
	if [ -n "$$MATHJAX_SRC" ]; then EXTRA="--mathjax-src $$MATHJAX_SRC" ; fi ; \
	if [ -n "$$MATHJAX_SRI" ]; then EXTRA="$$EXTRA --mathjax-integrity $$MATHJAX_SRI" ; fi ; \
	cd src && cargo run -q --example math_demo -p myst-md-rs -- \
		-o "$(MATH_DEMO_MYST)" $$EXTRA \
		"$(MATH_DEMO_MYST)"/input.md
	@for f in ratex.html mathjax.html imgmath.html; do \
		test -e "$(MATH_DEMO_MYST)"/$$f && \
			echo "  -> $(MATH_DEMO_MYST)/$$f" || \
			(echo "FAIL: missing $$f" && exit 1); \
	done
	@grep -q 'data-renderer="ratex"' "$(MATH_DEMO_MYST)"/ratex.html
	@grep -q 'class="math notranslate' "$(MATH_DEMO_MYST)"/mathjax.html
	@grep -q '<script defer src=' "$(MATH_DEMO_MYST)"/mathjax.html
	@grep -q 'data:image/svg+xml;base64' "$(MATH_DEMO_MYST)"/imgmath.html

# --- sphinxdocrs: read conf.py + pick math renderer ------------------
demo-math-sphinx:
	mkdir -p "$(MATH_DEMO_SPHINX)/mathjax" "$(MATH_DEMO_SPHINX)/imgmath" \
		"$(MATH_DEMO_SPHINX)/ratex"
	printf '%s\n' \
		"extensions = ['sphinx.ext.mathjax']" \
		"mathjax_path = 'https://cdn.jsdelivr.net/npm/mathjax@3/es5/tex-mml-chtml.js'" \
		"mathjax_options = {'async': 'async'}" \
		> "$(MATH_DEMO_SPHINX)"/mathjax/conf.py
	printf '%s\n' \
		"extensions = ['sphinx.ext.imgmath']" \
		"imgmath_image_format = 'svg'" \
		"imgmath_latex = '/usr/bin/latex'" \
		> "$(MATH_DEMO_SPHINX)"/imgmath/conf.py
	printf '%s\n' \
		"import sys, os" \
		"sys.path.insert(0, os.path.abspath('.'))" \
		"extensions = ['dsport.ext.ratex']" \
		> "$(MATH_DEMO_SPHINX)"/ratex/conf.py
	mkdir -p "$(MATH_DEMO_SPHINX)"/ratex/dsport/ext
	touch "$(MATH_DEMO_SPHINX)"/ratex/dsport/__init__.py "$(MATH_DEMO_SPHINX)"/ratex/dsport/ext/__init__.py
	echo "def setup(app): pass" > "$(MATH_DEMO_SPHINX)"/ratex/dsport/ext/ratex.py
	printf '%s\n' \
		'Math demo' \
		'=========' \
		'' \
		'Inline: :math:`E = mc^2` in a paragraph.' \
		'' \
		'.. math::' \
		'' \
		'   \int_0^1 x^2 \, dx = \frac{1}{3}' \
		'' \
		> "$(MATH_DEMO_SPHINX)"/ratex/index.rst
	cd src && cargo run -q --example read_conf -p sphinxdocrs -- \
		-o "$(MATH_DEMO_SPHINX)" \
		"$(MATH_DEMO_SPHINX)"/mathjax/conf.py \
		"$(MATH_DEMO_SPHINX)"/imgmath/conf.py \
		"$(MATH_DEMO_SPHINX)"/ratex/conf.py
	@grep -q "effective_math_renderer=mathjax" "$(MATH_DEMO_SPHINX)"/report.txt
	@grep -q "effective_math_renderer=imgmath" "$(MATH_DEMO_SPHINX)"/report.txt
	@grep -q "effective_math_renderer=ratex"   "$(MATH_DEMO_SPHINX)"/report.txt
	cd src/sphinxdocrs && cargo run -q -p sphinxdocrs --bin \
		sphinx-build-rs -- "$(MATH_DEMO_SPHINX)"/ratex "$(MATH_DEMO_SPHINX)"/html
	@echo "  -> $(MATH_DEMO_SPHINX)/report.txt"
	@echo "  -> $(MATH_DEMO_SPHINX)/html"

# --- sphinxdocrs: fetch+cache MathJax bundle & compute SRI integrity -
# Uses Python stdlib (urllib.request + hashlib + base64) under the hood
# so no extra Rust crates are pulled in. Output:
#
#   $(MATH_DEMO_SPHINX)/mathjax.mathjax.json   <-- {url,path,algo,integrity}
#   $(MATH_DEMO_SPHINX)/mathjax.mathjax.html   <-- <script defer ... integrity="...">
#   $(MATH_DEMO_SPHINX)/_cache/<sha>/<file>    <-- cached bundle bytes
#
# These match the Sphinx 1.8+ `app.add_js_file(filename, integrity=...)`
# API (note: `add_javascript` / `add_stylesheet` were the pre-1.8 names
# and were removed in Sphinx 4.0; use `add_js_file` / `add_css_file`).
demo-math-fetch-mathjax: demo-math-sphinx
	cd src && cargo run -q --example fetch_mathjax -p sphinxdocrs -- \
		-o "$(MATH_DEMO_SPHINX)" \
		"$(MATH_DEMO_SPHINX)"/mathjax/conf.py
	@test -e "$(MATH_DEMO_SPHINX)"/mathjax.mathjax.json
	@grep -q '"integrity": "sha384-' "$(MATH_DEMO_SPHINX)"/mathjax.mathjax.json
	@echo "  -> $(MATH_DEMO_SPHINX)/mathjax.mathjax.{json,html}"

# ========== CLEAN ==========
clean:
	cd src && cargo clean

# ========== CLONE UPSTREAM ==========

CLONE_MY_REPOS_INSTEAD ?= 1
CLONE_MY_REPOS_PREFIX ?= https://github.com/westurner

ifeq ($(CLONE_MY_REPOS_INSTEAD),1)
DOCUTILS_REPO ?= $(CLONE_MY_REPOS_PREFIX)/docutils
PYGMENTS_REPO ?= $(CLONE_MY_REPOS_PREFIX)/pygments
SPHINX_REPO ?= $(CLONE_MY_REPOS_PREFIX)/sphinx
RATEX_REPO ?= $(CLONE_MY_REPOS_PREFIX)/RaTeX
MYST_PARSER_REPO ?= $(CLONE_MY_REPOS_PREFIX)/MyST-Parser
MARKDOWN_IT_REPO ?= $(CLONE_MY_REPOS_PREFIX)/markdown-it-py
MINIJINJA_REPO ?= $(CLONE_MY_REPOS_PREFIX)/minijinja
JINJA2_REPO ?= $(CLONE_MY_REPOS_PREFIX)/jinja2
else
DOCUTILS_REPO ?= https://github.com/docutils/docutils
PYGMENTS_REPO ?= https://github.com/pygments/pygments
SPHINX_REPO ?= https://github.com/sphinx-doc/sphinx
RATEX_REPO ?= https://github.com/erweixin/RaTeX
MYST_PARSER_REPO ?= https://github.com/executablebooks/MyST-Parser
MARKDOWN_IT_REPO ?= https://github.com/executablebooks/markdown-it-py
MINIJINJA_REPO ?= https://github.com/mitsuhiko/minijinja
JINJA2_REPO ?= https://github.com/pallets/jinja2
endif

# DOCUTILS_REPO ?=    https://github.com/westurner/docutils
# PYGMENTS_REPO ?=    https://github.com/westurner/pygments
# SPHINX_REPO ?=      https://github.com/westurner/sphinx
# RATEX_REPO ?=       https://github.com/westurner/RaTeX
# MYST_PARSER_REPO ?= https://github.com/westurner/MyST-Parser
# MARKDOWN_IT_REPO ?= https://github.com/westurner/markdown-it-py
# MINIJINJA_REPO ?=   https://github.com/westurner/minijinja
# JINJA2_REPO ?=      https://github.com/westurner/jinja2

clone-upstream: \
	clone-docutils \
	clone-pygments \
	clone-sphinx \
	clone-ratex \
	clone-myst-parser \
	clone-markdown-it-py \
	clone-minijinja \
	clone-jinja2

clone-docutils:
	@if [ ! -d "src/docutils" ]; then \
		git clone $(DOCUTILS_REPO) src/docutils; \
	else \
		echo "src/docutils already exists."; \
	fi

clone-pygments:
	@if [ ! -d "src/pygments" ]; then \
		git clone $(PYGMENTS_REPO) src/pygments; \
	else \
		echo "src/pygments already exists."; \
	fi

clone-sphinx:
	@if [ ! -d "src/sphinx" ]; then \
		git clone $(SPHINX_REPO) src/sphinx; \
	else \
		echo "src/sphinx already exists."; \
	fi

RATEX_PATH ?= src/RaTeX
clone-ratex:
	@if [ ! -d "$(RATEX_PATH)" ]; then \
		git clone $(RATEX_REPO) $(RATEX_PATH); \
	else \
		echo "$(RATEX_PATH) already exists."; \
	fi


MYST_PARSER_PATH ?= src/MyST-Parser
clone-myst-parser:
	@if [ ! -d "$(MYST_PARSER_PATH)" ]; then \
		git clone $(MYST_PARSER_REPO) $(MYST_PARSER_PATH); \
	else \
		echo "$(MYST_PARSER_PATH) already exists."; \
	fi


MARKDOWN_IT_PATH ?= src/markdown-it-py
clone-markdown-it-py:
	@if [ ! -d "$(MARKDOWN_IT_PATH)" ]; then \
		git clone $(MARKDOWN_IT_REPO) $(MARKDOWN_IT_PATH); \
	else \
		echo "$(MARKDOWN_IT_PATH) already exists."; \
	fi


MINIJINJA_PATH ?= src/minijinja
clone-minijinja:
	@if [ ! -d "$(MINIJINJA_PATH)" ]; then \
		git clone $(MINIJINJA_REPO) $(MINIJINJA_PATH); \
	else \
		echo "$(MINIJINJA_PATH) already exists."; \
	fi


JINJA2_PATH ?= src/jinja2
clone-jinja2:
	@if [ ! -d "$(JINJA2_PATH)" ]; then \
		git clone $(JINJA2_REPO) $(JINJA2_PATH); \
	else \
		echo "$(JINJA2_PATH) already exists."; \
	fi


# ========== COVERAGE ==========
cov: cov-docutilsrs cov-pygmentsrs cov-sphinxdocrs cov-mathrenderrs cov-myst-md-rs

cov-docutilsrs:
	cd src/docutilsrs && cargo llvm-cov --show-missing-lines

cov-pygmentsrs:
	cd src/pygmentsrs && cargo llvm-cov --show-missing-lines

cov-sphinxdocrs:
	cd src/sphinxdocrs && cargo llvm-cov --show-missing-lines

cov-mathrenderrs:
	cd src/mathrenderrs && cargo llvm-cov --show-missing-lines

cov-myst-md-rs:
	cd src/myst-md-rs && cargo llvm-cov --show-missing-lines


# ========== prek ==========

PREK=set -x; time prek --log-file tmp/prek.log
PREK=set -x; RUSTC_WRAPPER=sccache time prek --log-file tmp/prek.log

prek:
	$(PREK)

prek-python-develop-all: \
	prek-python-develop-pygmentsrs \
	prek-python-develop-docutilsrs \
	prek-python-develop-sphinxdocrs 

# How to update these:
prek-print-makefile-tasks:
	@printf '\n\n#####\n' | tee -a Makefile
	@set -x; cat .pre-commit-config.yaml | grep 'id:' | awk '{ print ".PHONY: prek-"$$3"\nprek-"$$3":\n\t$$(PREK) "$$3"\n" }' | tee -a Makefile
	@set -x; (echo ".PHONY: prek-python-develop-all"; echo "prek-python-develop-all:"; echo $$'\t''set -x; time $$(MAKE) \'; cat ./Makefile | grep '^prek-python-develop' | grep -v '^prek-python-develop-all' | sed 's/\(.*\):$$/\t\1 \\/') | tee -a Makefile




#####
.PHONY: prek-cargo-test
prek-cargo-test:
	$(PREK) cargo-test

.PHONY: prek-cargo-fmt
prek-cargo-fmt:
	$(PREK) cargo-fmt

.PHONY: prek-cargo-clippy
prek-cargo-clippy:
	$(PREK) cargo-clippy

.PHONY: prek-python-test
prek-python-test:
	$(PREK) python-test

.PHONY: prek-python-develop-pygmentsrs
prek-python-develop-pygmentsrs:
	$(PREK) python-develop-pygmentsrs

.PHONY: prek-python-develop-docutilsrs
prek-python-develop-docutilsrs:
	$(PREK) python-develop-docutilsrs

.PHONY: prek-python-develop-ratex-py
prek-python-develop-ratex-py:
	$(PREK) python-develop-ratex-py

.PHONY: prek-python-develop-myst-md-rs
prek-python-develop-myst-md-rs:
	$(PREK) python-develop-myst-md-rs

.PHONY: prek-python-develop-markupsafers
prek-python-develop-markupsafers:
	$(PREK) python-develop-markupsafers

.PHONY: prek-python-develop-jinja2rs
prek-python-develop-jinja2rs:
	$(PREK) python-develop-jinja2rs

.PHONY: prek-python-develop-mathrenderrs
prek-python-develop-mathrenderrs:
	$(PREK) python-develop-mathrenderrs

.PHONY: prek-python-develop-sphinxdocrs
prek-python-develop-sphinxdocrs:
	$(PREK) python-develop-sphinxdocrs

.PHONY: prek-python-develop-all
prek-python-develop-all:
	set -x; time $(MAKE) \
	prek-python-develop-pygmentsrs \
	prek-python-develop-docutilsrs \
	prek-python-develop-ratex-py \
	prek-python-develop-myst-md-rs \
	prek-python-develop-markupsafers \
	prek-python-develop-jinja2rs \
	prek-python-develop-mathrenderrs \
	prek-python-develop-sphinxdocrs


SPHINXBUILDRS=sphinx-build-rs
SPHINXBUILDRS='cargo run --bin sphinx-build-rs --'
SPHINXDOCRS_BIBTEX ?= 0

OTHERDOCS_PACKAGES := sphinx sphinxdocrs docutilsrs
OTHERDOCS_DOCS_sphinx := src/sphinx/doc
OTHERDOCS_DOCS_sphinxdocrs := src/sphinxdocrs/docs
OTHERDOCS_DOCS_docutilsrs := src/docutilsrs/docs

OTHERDOCS_PY_SETUP_sphinx = uv pip install --directory src/sphinx -e . --group docs
OTHERDOCS_PY_SETUP_sphinxdocrs = \
	uv pip install --directory src/sphinx -e . --group docs && \
	uv pip install --directory src/MyST-Parser -e . && \
	uv pip install --directory src/sphinxdocrs -e .
OTHERDOCS_PY_SETUP_docutilsrs = \
	uv pip install --directory src/sphinx -e . --group docs && \
	uv pip install --directory src/MyST-Parser -e .

OTHERDOCS_RS_SETUP_sphinx = uv pip install --directory src/sphinx -e . --group docs
OTHERDOCS_RS_SETUP_sphinxdocrs = :
OTHERDOCS_RS_SETUP_docutilsrs = :

OTHERDOCS_PY_SPHINXBUILD = $(abspath src/.venv/bin/sphinx-build)

# The parity build must reread every document; otherwise source docs with
# unchanged mtimes can keep doctrees produced by an older implementation.
OTHERDOCS_PY_SPHINXOPTS_sphinx = -E
ifeq ($(filter 0 false,$(SPHINXDOCRS_BIBTEX)),)
OTHERDOCS_PY_SPHINXOPTS_sphinxdocrs = -D extensions=sphinxdocrs.bibtex,myst_parser
OTHERDOCS_PY_PREBUILD_sphinxdocrs =
else
OTHERDOCS_PY_SPHINXOPTS_sphinxdocrs = -D extensions=myst_parser
OTHERDOCS_PY_PREBUILD_sphinxdocrs = \
	@rm -f $(OTHERDOCS_DOCS_sphinxdocrs)/_build_py/html/bibliography.tex \
		$(OTHERDOCS_DOCS_sphinxdocrs)/_build_py/html/bibliography.jsonld
endif
OTHERDOCS_PY_SPHINXOPTS_docutilsrs = -E -D extensions=myst_parser

OTHERDOCS_RS_SPHINXBUILD_sphinx = 'SPHINXDOCRS_NATIVE=1 SPHINXDOCRS_BIBTEX=0 SPHINXDOCRS_WEBMCP=0 cargo run --bin sphinx-build-rs --'
OTHERDOCS_RS_SPHINXOPTS_sphinx = -E
OTHERDOCS_RS_PREBUILD_sphinx = \
	$(OTHERDOCS_PY_SPHINXBUILD) -M clean $(abspath $(OTHERDOCS_DOCS_sphinx)) $(abspath $(OTHERDOCS_DOCS_sphinx)/_build_rs)
OTHERDOCS_RS_SPHINXBUILD_sphinxdocrs = \
	'SPHINXDOCRS_NATIVE=1 SPHINXDOCRS_BIBTEX=0 SPHINXDOCRS_WEBMCP=0 cargo run --manifest-path ../../../Cargo.toml -p sphinxdocrs --features csl-citeproc --bin sphinx-build-rs --'
OTHERDOCS_RS_SPHINXOPTS_sphinxdocrs =
OTHERDOCS_RS_SPHINXBUILD_docutilsrs = \
	'SPHINXDOCRS_NATIVE=1 SPHINXDOCRS_BIBTEX=0 SPHINXDOCRS_WEBMCP=0 cargo run --manifest-path ../../../Cargo.toml -p sphinxdocrs --bin sphinx-build-rs --'
OTHERDOCS_RS_SPHINXOPTS_docutilsrs = -E

# If an earlier build enabled WebMCP, clear it once so its generated files and
# page references cannot survive. Otherwise preserve Sphinx's incremental cache.
OTHERDOCS_RS_PREBUILD_sphinxdocrs = \
	@if test -f $(OTHERDOCS_DOCS_sphinxdocrs)/_build_rs/html/_static/webmcp.js || \
	    test -f $(OTHERDOCS_DOCS_sphinxdocrs)/_build_rs/html/webmcp.json; then \
	  $(MAKE) -C $(OTHERDOCS_DOCS_sphinxdocrs) clean BUILDDIR=_build_rs; \
	fi

# The build targets share one recipe; each package supplies its source tree,
# dependency setup, and Python/Rust Sphinx command above.
define otherdocs-build-rules
.PHONY: otherdocs-$(1)-py otherdocs-$(1)-rs
otherdocs-$(1)-py:
	$$(OTHERDOCS_PY_PREBUILD_$(1))
	$$(OTHERDOCS_PY_SETUP_$(1))
	$$(MAKE) -C $$(OTHERDOCS_DOCS_$(1)) html SPHINXBUILD="$$(OTHERDOCS_PY_SPHINXBUILD)" BUILDDIR=_build_py SPHINXOPTS="$$(OTHERDOCS_PY_SPHINXOPTS_$(1))"

otherdocs-$(1)-rs:
	$$(OTHERDOCS_RS_PREBUILD_$(1))
	$$(OTHERDOCS_RS_SETUP_$(1))
	$$(MAKE) -C $$(OTHERDOCS_DOCS_$(1)) html SPHINXBUILD=$$(OTHERDOCS_RS_SPHINXBUILD_$(1)) BUILDDIR=_build_rs SPHINXOPTS="$$(OTHERDOCS_RS_SPHINXOPTS_$(1))"
endef

$(foreach pkg,$(OTHERDOCS_PACKAGES),$(eval $(call otherdocs-build-rules,$(pkg))))

otherdocs-sphinx: otherdocs-sphinx-py otherdocs-sphinx-rs otherdocs-sphinx-diff

otherdocs-sphinx-diff: otherdocs-sphinx-py otherdocs-sphinx-rs
	@set +e; \
	diff -Naur src/sphinx/doc/_build_py/html src/sphinx/doc/_build_rs/html > otherdocs-sphinx-py-rs.diff; diff_status=$$?; \
	python3 tools/sphinx_html_diff.py --python-html src/sphinx/doc/_build_py/html --rust-html src/sphinx/doc/_build_rs/html --source src/sphinx/doc > otherdocs-sphinx-py-rs.diffreport.txt; semantic_status=$$?; \
	ls -al otherdocs-sphinx-py-rs.diffreport.txt; \
	if test $$semantic_status -ne 0; then echo "Sphinx semantic parity check failed"; fi; \
	$(MAKE) otherdocs-sphinx-text-diff; text_status=$$?; \
	ls -al otherdocs-sphinx-py-rs.diff*; \
	if test $$diff_status -gt 1; then exit $$diff_status; fi; \
	if test $$text_status -ne 0; then exit $$text_status; fi; \
	exit $$semantic_status

otherdocs-sphinx-diff-bytes: otherdocs-sphinx-byte-diff

otherdocs-sphinx-byte-diff:
	diff -Naur -x .doctrees -x .buildinfo src/sphinx/doc/_build_py/html src/sphinx/doc/_build_rs/html > otherdocs-sphinx-py-rs-byte.diff; status=$$?; \
	ls -al otherdocs-sphinx-py-rs-byte.diff; \
	if test $$status -eq 1; then echo "Sphinx byte-level output differs"; fi; \
	exit $$status

otherdocs-sphinx-text-diff:
	@set +e; \
	diff -Nur -x .doctrees -x .buildinfo src/sphinx/doc/_build_py/html src/sphinx/doc/_build_rs/html > otherdocs-sphinx-py-rs-text.diff; diff_status=$$?; \
	ls -al otherdocs-sphinx-py-rs-text.diff; \
	if test $$diff_status -eq 1; then echo "Sphinx text-level output differs"; fi; \
	$(MAKE) otherdocs-sphinx-text-diffstat; stat_status=$$?; \
	if test $$stat_status -ne 0; then exit $$stat_status; fi; \
	if test $$diff_status -gt 1; then exit $$diff_status; fi; \
	exit 0

otherdocs-sphinx-diffstat: otherdocs-sphinx-py otherdocs-sphinx-rs
	$(MAKE) otherdocs-sphinx-text-diff

otherdocs-sphinx-bytes: otherdocs-sphinx-py otherdocs-sphinx-rs
	$(MAKE) otherdocs-sphinx-byte-diff

#DIFFSTAT ?= diffstat --file
DIFFSTAT = cargo run --quiet --bin diffstat -- --file

otherdocs-sphinx-text-diffstat:
	#${DIFFSTAT} otherdocs-sphinx-py-rs-text.diff --format jsonlines --show-line-ranges #--show-actual-diffs
	${DIFFSTAT} otherdocs-sphinx-py-rs-text.diff > otherdocs-sphinx-py-rs-text.diffstat

# The Rust package docs use MyST sources, so their two output trees are
# compared as HTML patches. Sphinx's upstream docs keep the semantic comparator
# above, which also enforces its stricter parity thresholds.
define otherdocs-parity-rules
.PHONY: otherdocs-$(1) otherdocs-$(1)-diff otherdocs-$(1)-diffstat otherdocs-$(1)-bytes
otherdocs-$(1): otherdocs-$(1)-py otherdocs-$(1)-rs otherdocs-$(1)-diff

otherdocs-$(1)-diff: otherdocs-$(1)-py otherdocs-$(1)-rs
	diff -Nur -x .doctrees -x .buildinfo $$(OTHERDOCS_DOCS_$(1))/_build_py/html $$(OTHERDOCS_DOCS_$(1))/_build_rs/html > otherdocs-$(1)-py-rs.diff; status=$$$$?; \
	ls -al otherdocs-$(1)-py-rs.diff; \
	if test $$$$status -eq 1; then echo "$(1) HTML output differs"; fi; \
	if test $$$$status -gt 1; then exit $$$$status; fi; \
	exit $$$$status

otherdocs-$(1)-diffstat: otherdocs-$(1)-py otherdocs-$(1)-rs
	diff -Nur -x .doctrees -x .buildinfo $$(OTHERDOCS_DOCS_$(1))/_build_py/html $$(OTHERDOCS_DOCS_$(1))/_build_rs/html > otherdocs-$(1)-py-rs.diff; status=$$$$?; \
	if test $$$$status -gt 1; then exit $$$$status; fi; \
	$$(DIFFSTAT) otherdocs-$(1)-py-rs.diff --format jsonlines --show-line-ranges > otherdocs-$(1)-py-rs.diffstat.jsonl; stat_status=$$$$?; \
	if test $$$$stat_status -ne 0; then exit $$$$stat_status; fi; \
	cat otherdocs-$(1)-py-rs.diffstat.jsonl; \
	if test $$$$status -eq 1; then echo "$(1) HTML output differs"; fi; \
	exit $$$$status

otherdocs-$(1)-bytes: otherdocs-$(1)-py otherdocs-$(1)-rs
	diff -Naur -x .doctrees -x .buildinfo $$(OTHERDOCS_DOCS_$(1))/_build_py/html $$(OTHERDOCS_DOCS_$(1))/_build_rs/html > otherdocs-$(1)-py-rs-bytes.diff; status=$$$$?; \
	ls -al otherdocs-$(1)-py-rs-bytes.diff; \
	if test $$$$status -eq 1; then echo "$(1) byte-level output differs"; fi; \
	if test $$$$status -gt 1; then exit $$$$status; fi; \
	exit $$$$status
endef

$(foreach pkg,sphinxdocrs docutilsrs,$(eval $(call otherdocs-parity-rules,$(pkg))))

otherdocs-sphinx-serve:
	python -m http.server -d src/sphinx/doc/

otherdocs-clean:
	rm -rf src/sphinx/doc/_build_rs
	rm -rf src/sphinx/doc/_build_py


otherdocs-jinja2:
	@#pip install -e src/jinja2/ --group docs
	uv pip install -v --directory src/jinja2 -e . --group docs
	ls -al src/jinja2/docs/Makefile
	SPHINXBUILD=sphinx-build-rs make -C src/jinja2/docs html

otherdocs-cpython:

otherdocs-linux:

otherdocs-todo-cpp:


MANPAGE_DOCS_DIRS := \
	src/docindexrs-cli/docs \
	src/docutilsrs/docs \
	src/jinja2rs/docs \
	src/leanblueprintrs/docs \
	src/pygmentsrs/docs \
	src/rdfhdt/docs \
	src/sphinxdocrs/docs \
	src/sustainablefactory/src/transform_md/docs

MANPAGE_PROGRAMS_DOCUTILSRS := \
	docutils-rs \
	rst2html-rs \
	rst2html4-rs \
	rst2html5-rs \
	rst2latex-rs \
	rst2man-rs \
	rst2odt-rs \
	rst2pseudoxml-rs \
	rst2s5-rs \
	rst2xetex-rs

MANPAGE_PROGRAMS_SPHINXDOCRS := \
	sphinx-apidoc-rs \
	sphinx-autodoc-rs \
	sphinx-autogen-rs \
	sphinx-build-rs \
	sphinx-errors-rs \
	sphinx-outline-rs \
	sphinx-quickstart-rs \
	sphinx-source-status \
	sphinxgrep \
	sg


MANPAGE_PROGRAMS_DOCINDEXRS := docindex
MANPAGE_PROGRAMS_JINJA2RS := jinja2-rs j2substrs
MANPAGE_PROGRAMS_LEANBLUEPRINTRS := leanblueprint-rs
MANPAGE_PROGRAMS_NBCONVERTRS := nbconvertrs
MANPAGE_PROGRAMS_PYGMENTSRS := pygmentize-rs
MANPAGE_PROGRAMS_RDFHDT := rdfhdt

MANPAGE_PROGRAM_SRCS := \
	$(patsubst %,src/docindexrs-cli/docs/%.md,$(MANPAGE_PROGRAMS_DOCINDEXRS)) \
	$(patsubst %,src/docutilsrs/docs/%.md,$(MANPAGE_PROGRAMS_DOCUTILSRS)) \
	$(patsubst %,src/jinja2rs/docs/%.md,$(MANPAGE_PROGRAMS_JINJA2RS)) \
	$(patsubst %,src/leanblueprintrs/docs/%.md,$(MANPAGE_PROGRAMS_LEANBLUEPRINTRS)) \
	$(patsubst %,src/pygmentsrs/docs/%.md,$(MANPAGE_PROGRAMS_PYGMENTSRS)) \
	$(patsubst %,src/rdfhdt/docs/%.md,$(MANPAGE_PROGRAMS_RDFHDT)) \
	$(patsubst %,src/sphinxdocrs/docs/%.md,$(MANPAGE_PROGRAMS_SPHINXDOCRS)) \
	$(patsubst %,src/sustainablefactory/src/transform_md/docs/%.md,$(MANPAGE_PROGRAMS_NBCONVERTRS))

MANPAGE_PROGRAM_OUTS := \
	$(patsubst %,src/docindexrs-cli/docs/_build/man/%.1,$(MANPAGE_PROGRAMS_DOCINDEXRS)) \
	$(patsubst %,src/docutilsrs/docs/_build/man/%.1,$(MANPAGE_PROGRAMS_DOCUTILSRS)) \
	$(patsubst %,src/jinja2rs/docs/_build/man/%.1,$(MANPAGE_PROGRAMS_JINJA2RS)) \
	$(patsubst %,src/leanblueprintrs/docs/_build/man/%.1,$(MANPAGE_PROGRAMS_LEANBLUEPRINTRS)) \
	$(patsubst %,src/pygmentsrs/docs/_build/man/%.1,$(MANPAGE_PROGRAMS_PYGMENTSRS)) \
	$(patsubst %,src/rdfhdt/docs/_build/man/%.1,$(MANPAGE_PROGRAMS_RDFHDT)) \
	$(patsubst %,src/sphinxdocrs/docs/_build/man/%.1,$(filter-out sg,$(MANPAGE_PROGRAMS_SPHINXDOCRS))) \
	src/sphinxdocrs/docs/_build/man/sg.7 \
	$(patsubst %,src/sustainablefactory/src/transform_md/docs/_build/man/%.1,$(MANPAGE_PROGRAMS_NBCONVERTRS))

.PHONY: manpages
manpages:
	@for dir in $(MANPAGE_DOCS_DIRS); do \
		$(MAKE) -C "$$dir" html man; \
	done
	$(MAKE) manpages-ls-with-src

.PHONY: manpages-ls
manpages-ls:
	ls -ld $(MANPAGE_PROGRAM_OUTS) $(addsuffix /_build/man/*-cli.1,$(MANPAGE_DOCS_DIRS))

.PHONY: manpages-ls-with-src
manpages-ls-with-src:
	ls -ld \
		$(addsuffix /cli.md,$(MANPAGE_DOCS_DIRS)) \
		$(MANPAGE_PROGRAM_SRCS) \
		$(MANPAGE_PROGRAM_OUTS)

.PHONY: manpages-open-all
manpages-open-all:
	man $$(ls $(addsuffix /_build/man/*,$(MANPAGE_DOCS_DIRS)))