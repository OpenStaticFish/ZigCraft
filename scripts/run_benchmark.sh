#!/usr/bin/env bash
set -euo pipefail

duration=60
presets="low,medium,high"
scenarios="stationary,traversal,rapid-turn,teleport-eviction"
benchmark_world="overworld"
output_dir="docs/benchmarks/results"
per_preset_timeout=600
overwrite=false
keep_going=false

while [[ $# -gt 0 ]]; do
    case "$1" in
        --duration)
            duration="$2"
            shift 2
            ;;
        --presets)
            presets="$2"
            shift 2
            ;;
        --scenarios) scenarios="$2"; shift 2 ;;
        --benchmark-world) benchmark_world="$2"; shift 2 ;;
        --benchmark-fixture) printf '%s\n' '--benchmark-fixture was removed; benchmark fixtures are unsupported.' >&2; exit 2 ;;
        --overwrite) overwrite=true; shift ;;
        --keep-going) keep_going=true; shift ;;
        --output-dir)
            output_dir="$2"
            shift 2
            ;;
        --per-preset-timeout)
            per_preset_timeout="$2"
            shift 2
            ;;
        *)
            printf 'Unknown argument: %s\n' "$1" >&2
            exit 2
            ;;
    esac
done

mkdir -p "$output_dir"

# Keep runner provenance in the same captured log as the timings on failure.
printf 'Benchmark commit: %s\n' "$(git rev-parse HEAD)"
LC_ALL=C lscpu | grep -E '^CPU\(s\):|^Model name:' || true

IFS=',' read -r -a preset_list <<< "$presets"
IFS=',' read -r -a scenario_list <<< "$scenarios"

failed=()
for preset in "${preset_list[@]}"; do
    for scenario in "${scenario_list[@]}"; do
        output_file="$output_dir/$preset/$scenario.json"
        if [[ "$overwrite" == true ]]; then
            rm -f -- "$output_file" "$output_file.slo-failure.json"
        elif [[ -e "$output_file" || -e "$output_file.slo-failure.json" ]]; then
            printf 'Refusing to overwrite benchmark evidence for %s\n' "$output_file" >&2
            exit 1
        fi
        mkdir -p "$(dirname "$output_file")"
        printf 'Running benchmark %s/%s -> %s\n' "$preset" "$scenario" "$output_file"
        benchmark_cmd=(zig build benchmark -Doptimize=ReleaseFast -Dbenchmark-preset="$preset" -Dbenchmark-scenario="$scenario" -Dbenchmark-world="$benchmark_world" -Dbenchmark-duration="$duration" -Dbenchmark-output="$output_file")
        if [[ -z "${IN_NIX_SHELL:-}" ]]; then
            benchmark_cmd=(devenv shell --profile graphics -- "${benchmark_cmd[@]}")
        fi
        if timeout --preserve-status "${per_preset_timeout}s" "${benchmark_cmd[@]}" &&
            bash "$(dirname "$0")/validate_benchmark_artifact.sh" --result "$output_file"; then
            continue
        else
            status=$?
        fi
        [[ "$keep_going" == true ]] || exit "$status"
        failed+=("$preset/$scenario")
    done
done

if (( ${#failed[@]} )); then
    printf 'Failed benchmark scenarios: %s\n' "${failed[*]}" >&2
    exit 1
fi
