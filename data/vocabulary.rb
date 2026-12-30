#!/usr/bin/env ruby
# frozen_string_literal: true

require 'json'
require 'net/http'
require 'open3'
require 'yaml'

# Read committed blobs, never the checkout's potentially modified working files.
def upstream_file(pin, path, checkout)
  if checkout
    output, status = Open3.capture2('git', '-C', checkout, 'show', "#{pin.fetch('commit')}:#{path}")
    abort "Cannot read pinned upstream file #{path}" unless status.success?
    output
  else
    uri = URI("https://raw.githubusercontent.com/#{pin.fetch('repository')}/#{pin.fetch('commit')}/#{path}")
    response = Net::HTTP.get_response(uri)
    abort "#{uri}: HTTP #{response.code}" unless response.is_a?(Net::HTTPOK)
    response.body
  end
end

mode, checkout = ARGV
abort 'Usage: ruby data/vocabulary.rb --write|--check [POSTSCRIPT_CHECKOUT]' unless
  %w[--write --check].include?(mode) && ARGV.size <= 2

pin = YAML.safe_load(File.read(File.join(__dir__, 'upstream.yml')))
abort 'Pin must name a full commit SHA' unless pin.fetch('commit').match?(/\A[0-9a-f]{40}\z/)
expected_files = %w[data/guide_operators.yml data/operator_overrides.yml]
abort 'Pin must list guide then overrides' unless pin.fetch('files') == expected_files
guide, overrides = expected_files.map do |path|
  YAML.safe_load(upstream_file(pin, path, checkout)).fetch('operators')
end

# Match Postscript::Model::Vocabulary: overrides replace individual fields,
# and operators that exist only in overrides are included.
merged = guide.merge(overrides) { |_name, original, override| original.merge(override) }
levels = merged.sort.to_h.transform_values { |fields| fields.fetch('level') }
abort 'Empty upstream vocabulary' if levels.empty?
levels.each do |name, level|
  # Rust consumes this canonical, one-entry-per-line JSON subset without a
  # general JSON dependency. Reject names needing escaping instead of emitting
  # data the reader cannot understand.
  abort "Unsupported operator name: #{name.inspect}" unless
    name.is_a?(String) && name.match?(/\A[\x21-\x7e]+\z/) && !name.match?(/["\\]/)
  abort "Missing or invalid level for #{name}" unless [1, 2, 3].include?(level)
end
export = "#{JSON.pretty_generate(levels)}\n"
# The eikogram-postscript crate embeds its own copy so `cargo package` can ship it.
destinations = %w[data/operators.json crates/eikogram-postscript/data/operators.json]
destinations.each do |relative|
  destination = File.expand_path(relative, File.dirname(__dir__))
  if mode == '--write'
    File.write(destination, export)
  else
    abort "#{relative} differs from pinned upstream; regenerate with --write" unless
      File.binread(destination) == export
  end
end
puts "#{mode.delete_prefix('--')}: #{levels.size} operators match #{pin.fetch('repository')}@#{pin.fetch('commit')}"
