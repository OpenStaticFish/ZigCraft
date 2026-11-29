require "json"
require "tmpdir"
require "yaml"

workflow = YAML.safe_load_file(".github/workflows/benchmark.yml")
trigger = workflow.fetch("on") { workflow.fetch(true) }
runners = trigger.dig("workflow_dispatch", "inputs", "runner", "options")
expected_testbeds = {
  "blacksmith-2vcpu-ubuntu-2404" => "blacksmith-2vcpu-ubuntu-2404-lavapipe-world-v2",
  "blacksmith-16vcpu-ubuntu-2404" => "blacksmith-16vcpu-ubuntu-2404-lavapipe-world-v2",
}
abort "untested benchmark runner" unless runners.sort == expected_testbeds.keys.sort
steps = workflow.dig("jobs", "benchmark", "steps")
suite = steps.find { |s| s["id"] == "suite" }
abort "hosted timings must be report-only" unless suite.dig("env", "ZIGCRAFT_BENCHMARK_REPORT_ONLY_TIMING") == "1"
step = steps.find { |s| s["name"] == "Publish Bencher trends" }
# Capture the CLI arguments from the shipped workflow step without contacting Bencher.
command = "bencher() { printf '%s\\n' \"$@\" > arguments; }\n" + step.fetch("run")

Dir.mktmpdir do |dir|
  expected_report = {}
  results = %w[low medium high].to_h do |preset|
    scenarios = %w[stationary traversal rapid-turn teleport-eviction].to_h do |scenario|
      fps = expected_report.size + 1
      expected_report["#{preset}/#{scenario}/5s"] = {
        "fps-p1" => {"value" => fps}, "fps-avg" => {"value" => fps + 1},
        "gpu-total-avg-ms" => {"value" => 10}, "draw-calls-avg" => {"value" => 100},
      }
      [scenario, {preset: preset, scenario: scenario, duration_s: 5, build: {sampled_scene: "world"},
                  frame_time_method: "uncapped-wall-clock", fps: {p1: fps, avg: fps + 1},
                  gpu_ms: {total: {avg: 10}}, draw_calls_avg: 100}]
    end
    [preset, scenarios]
  end
  File.write(File.join(dir, "benchmark-baseline.json"), JSON.generate(results: results))
  expected_testbeds.each do |runner, expected|
    env = {"BENCHER_TESTBED" => step.fetch("env").fetch("BENCHER_TESTBED").gsub('${{ matrix.runner }}', runner),
           "BENCHER_PROJECT" => "fixture", "BENCHER_BRANCH" => "dev", "RUNNER_TEMP" => dir}
    abort "publication failed" unless system(env, "bash", "-euo", "pipefail", "-c", command, chdir: dir)
    args = File.readlines(File.join(dir, "arguments"), chomp: true)
    abort "trend alerts must not fail the hosted benchmark" if args.include?("--err") || args.include?("--error-on-alert")
    abort "wrong testbed for #{runner}" unless args.fetch(args.index("--testbed") + 1) == expected
    abort "expected Bencher JSON adapter" unless args.fetch(args.index("--adapter") + 1) == "json"
    report = JSON.parse(File.read(args.fetch(args.index("--file") + 1)))
    abort "unexpected benchmark names or measures" unless report == expected_report
  end
end
puts "Bencher publication uses separate versioned testbeds and all 12 scenario measurements."
