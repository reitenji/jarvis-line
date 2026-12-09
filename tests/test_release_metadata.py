import os
import re
import shutil
import subprocess
from pathlib import Path

import pytest

from scripts import check_version_consistency


ROOT = Path(__file__).resolve().parents[1]


def test_repository_versions_are_consistent():
    versions = check_version_consistency.read_versions(ROOT)

    assert versions.package == "0.1.0"
    assert versions.module == versions.package
    assert versions.app == versions.package
    assert versions.bundle_build.isdigit()
    assert check_version_consistency.version_errors(versions) == []


def test_version_errors_report_each_mismatch():
    versions = check_version_consistency.Versions(
        package="0.3.0",
        module="0.2.2",
        app="0.2.1",
        bundle_build="five",
    )

    assert check_version_consistency.version_errors(versions) == [
        "Python module version 0.2.2 does not match package version 0.3.0.",
        "macOS app version 0.2.1 does not match package version 0.3.0.",
        "macOS bundle build must be numeric, got five.",
    ]


def test_workflows_pin_actions_to_reviewed_commits():
    references = {
        reference
        for path in (ROOT / ".github/workflows").glob("*.y*ml")
        for reference in re.findall(
            r"(?m)^[ \t]*(?:- )?uses:[ \t]*([^\s#]+)", path.read_text(encoding="utf-8")
        )
        if not reference.startswith("./.github/workflows/")
    }
    assert all(re.fullmatch(r"[^@\s]+@[0-9a-f]{40}", ref) for ref in references)
    assert references == {
        "actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1",
        "actions/setup-python@6d4fd22b20465ccc0f7354476588e8df7c9ca0e0",
        "actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9",
        "actions/download-artifact@9000827ccba6bdab643e8b6fd33ac0654aef8333",
        "anchore/sbom-action@66cbf4bc1f1c0d2edc94016e65bc221b6bb0ad6c",
    }


def test_general_ci_uses_only_read_only_contents_permission():
    ci = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
    assert "\npermissions:\n  contents: read\n\n" in ci
    assert ci.count("permissions:") == 1


@pytest.mark.skipif(os.name == "nt", reason="macOS artifact verification uses POSIX shell scripts")
def test_packaging_rejects_failed_mounted_app_signature(tmp_path):
    script = tmp_path / "scripts/verify-macos-artifacts.sh"
    script.parent.mkdir()
    shutil.copyfile(ROOT / "scripts" / script.name, script)
    app_root = tmp_path / "apps/macos/JarvisLine"
    (app_root / "scripts").mkdir(parents=True)
    for name in ("package-app.sh", "package-dmg.sh"):
        (app_root / "scripts" / name).symlink_to(shutil.which("true"))
    dist = app_root / "dist"
    executable = dist / "Jarvis Line.app/Contents/MacOS/JarvisLine"
    executable.parent.mkdir(parents=True)
    executable.touch(mode=0o755)
    for name in ("JarvisLine-macOS.dmg", "JarvisLine-macOS.dmg.sha256"):
        (dist / name).write_bytes(b"fixture")

    result = subprocess.run(
        ["bash", "-c", """
            plutil() { :; }
            shasum() { :; }
            hdiutil() {
                case "$1" in
                    attach) mkdir "$6/Jarvis Line.app" ;;
                    detach) rmdir "$2/Jarvis Line.app" ;;
                    *) return 1 ;;
                esac
            }
            codesign() {
                [[ $# == 4 && "$1 $2 $3" == "--verify --deep --strict" && -d "$4" ]] || return 1
                [[ "$4" == "$APP_PATH" ]] && return 0
                [[ "$4" == "$MOUNT_DIR/Jarvis Line.app" ]] || return 1
                return 42
            }
            source "$1"
        """, "fixture", str(script)],
        env={"PATH": os.defpath, "TMPDIR": str(tmp_path)},
        capture_output=True,
        text=True,
    )
    assert result.returncode == 42, (result.stdout, result.stderr)
    assert not list(tmp_path.glob("jarvis-line-dmg.*"))


def test_community_files_use_current_safe_support_flow():
    required_files = [
        ROOT / "CONTRIBUTING.md",
        ROOT / "CODE_OF_CONDUCT.md",
        ROOT / "SECURITY.md",
        ROOT / ".github/PULL_REQUEST_TEMPLATE.md",
        ROOT / ".github/ISSUE_TEMPLATE/config.yml",
        ROOT / ".github/ISSUE_TEMPLATE/bug_report.yml",
        ROOT / ".github/ISSUE_TEMPLATE/documentation.yml",
    ]
    assert all(path.is_file() for path in required_files)

    bug_template = (ROOT / ".github/ISSUE_TEMPLATE/bug_report.yml").read_text(
        encoding="utf-8"
    )
    issue_config = (ROOT / ".github/ISSUE_TEMPLATE/config.yml").read_text(
        encoding="utf-8"
    )

    assert "jarvis-line support-report --output" in bug_template
    assert "support-bundle" not in bug_template
    assert ".zip" not in bug_template.lower()
    assert "blank_issues_enabled: false" in issue_config
    assert "/discussions/categories/q-a" in issue_config
    assert "/discussions/categories/ideas" in issue_config
    assert "/security/advisories/new" in issue_config


def test_v1_readiness_files_and_preview_labels_are_present():
    assert (ROOT / "PRIVACY.md").is_file()
    assert (ROOT / "docs/SUPPORT-MATRIX.md").is_file()
    assert (ROOT / ".github/dependabot.yml").is_file()
    assert (ROOT / ".github/workflows/security.yml").is_file()

    package = (ROOT / "pyproject.toml").read_text(encoding="utf-8")
    menu_panel_source = (
        ROOT / "apps/macos/JarvisLine/Sources/JarvisLineApp.swift"
    ).read_text(encoding="utf-8")
    assert "Development Status :: 4 - Beta" in package
    assert 'Text("Preview · ' in menu_panel_source


def test_clean_install_and_sbom_checks_are_configured():
    install_script = ROOT / "scripts/verify_clean_install.py"
    ci_workflow = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
    release_workflow = (ROOT / ".github/workflows/release-artifacts.yml").read_text(
        encoding="utf-8"
    )

    assert install_script.is_file()
    assert "verify_clean_install.py" in ci_workflow
    assert "jarvis-line.spdx.json" in release_workflow
    assert "anchore/sbom-action@" in release_workflow
    assert "dependency-graph/sbom" not in release_workflow
    assert "syft-version: v1.42.3" in release_workflow
    assert "path: ./build/sbom-wheel" in ci_workflow
    assert "path: ./build/native-catalog" in release_workflow
    assert "needs: [native-sbom, portable, macos]" in release_workflow
    assert "python -m build" not in release_workflow
    assert "validate_sbom.py" in ci_workflow
    assert "validate_sbom.py" in release_workflow


def test_ci_avoids_duplicate_feature_push_and_pull_request_matrices():
    ci_workflow = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")

    assert "push:\n    branches: [develop, main]" in ci_workflow
    assert "pull_request:" in ci_workflow
    assert "cancel-in-progress: true" in ci_workflow


def test_security_audit_checks_optional_dependencies_without_pypi_project_lookup():
    security_workflow = (ROOT / ".github/workflows/security.yml").read_text(
        encoding="utf-8"
    )

    package = (ROOT / "pyproject.toml").read_text(encoding="utf-8")
    assert 'security = ["pip-audit==2.10.1"]' in package
    assert 'pip install -e ".[kokoro,piper,security,test]"' in security_workflow
    assert "pip_audit --local --skip-editable" in security_workflow
    assert "--strict" not in security_workflow


def test_kokoro_documentation_uses_shared_jarvis_home():
    recipe = (ROOT / "docs/recipes/kokoro.md").read_text(encoding="utf-8")
    support_matrix = (ROOT / "docs/SUPPORT-MATRIX.md").read_text(encoding="utf-8")
    assert "~/.jarvis-line/tts" in recipe
    assert "~/.codex/tts" not in recipe
    assert "jarvis-line kokoro verify\njarvis-line kokoro status" in recipe
    assert "PowerShell integration is implemented and smoke-tested" not in support_matrix


def test_guided_setup_documentation_is_present():
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    commands = (ROOT / "docs/COMMANDS.md").read_text(encoding="utf-8")
    app_readme = (ROOT / "apps/macos/JarvisLine/README.md").read_text(
        encoding="utf-8"
    )

    assert "jarvis-line setup" in readme
    assert "jarvis-line setup --default" in readme
    assert "setup inspect --language" in commands
    assert "setup apply --stdin --json" in commands
    assert "Setup Assistant" in app_readme
    assert "never edits agent Markdown" in app_readme


def test_attention_documentation_is_present():
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    commands = (ROOT / "docs/COMMANDS.md").read_text(encoding="utf-8")
    configuration = (ROOT / "docs/CONFIGURATION.md").read_text(encoding="utf-8")
    protocol = (ROOT / "docs/EVENT-PROTOCOL.md").read_text(encoding="utf-8")
    support_matrix = (ROOT / "docs/SUPPORT-MATRIX.md").read_text(encoding="utf-8")
    benchmark = (ROOT / "scripts/benchmark_attention_hook.py").read_text(
        encoding="utf-8"
    )

    assert "Attention alerts" in readme
    assert "request_user_input" in readme
    assert "attention_enabled" in commands
    assert "attention_enabled" in configuration
    assert "--attention-type input_required" in protocol
    assert "PermissionRequest" in support_matrix
    assert "RUNS = 30" in benchmark
    assert "P95_LIMIT_MS = 150.0" in benchmark
