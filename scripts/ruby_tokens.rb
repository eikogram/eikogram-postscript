# frozen_string_literal: true

require 'bundler/setup'
require 'postscript'
require 'json'
require 'yaml'
require 'fileutils'
require 'open3'

# The git gem includes spec/fixtures even though the published gem excludes it.
root = File.expand_path('../crates/eikogram-postscript-core/tests/fixtures', __dir__)
spec = Gem.loaded_specs.fetch('postscript')
revision = spec.source.revision
abort 'postscript must be pinned to a full git SHA' unless revision.match?(/\A[0-9a-f]{40}\z/)

license, status = Open3.capture2('git', '-C', spec.full_gem_path, 'show', "#{revision}:LICENSE")
abort 'Cannot read upstream license' unless status.success?
File.binwrite(File.join(root, 'LICENSE.upstream'), license)

upstream = File.join(root, 'upstream')
FileUtils.mkdir_p(upstream)
paths, status = Open3.capture2('git', '-C', spec.full_gem_path, 'ls-tree', '-r', '--name-only', revision,
                               'spec/fixtures')
abort 'Cannot list upstream fixtures' unless status.success?
inputs = paths.lines.map(&:chomp).select { |path| path.match?(/\.(ps|eps)\z/i) }.sort
abort 'No upstream PS/EPS fixtures found' if inputs.empty?
inputs.each do |path|
  destination = File.join(upstream, path.delete_prefix('spec/fixtures/'))
  FileUtils.mkdir_p(File.dirname(destination))
  bytes, status = Open3.capture2('git', '-C', spec.full_gem_path, 'show', "#{revision}:#{path}")
  abort "Cannot read #{path}" unless status.success?
  File.binwrite(destination, bytes)
end
File.write(File.join(root, 'upstream.yml'), {
  'repository' => 'https://github.com/eikogram/eikogram-postscript-ruby',
  'commit' => revision,
  'license' => 'BSD-2-Clause',
  'fixtures' => inputs
}.to_yaml)

# Canonical JSON: fixed key order, compact records, byte arrays for values.
# This keeps the offline Rust test dependency-free, including binary strings.
paths = Dir.glob('{upstream,focused}/**/*.{ps,eps}', base: root).sort
headers = paths.map do |path|
  source = File.binread(File.join(root, path))
  source_tokens = nil
  result = begin
    source_tokens = Postscript::Source::Lexer.tokenize(source)
    tokens = source_tokens.map do |token|
      { type: token.type, value: token.value.bytes, line: token.line,
        column: token.column, literal: token.literal }
    end
    { tokens: tokens }
  rescue Postscript::LexError => e
    { error: { message: e.message, line: e.source_position[0], column: e.source_position[1] } }
  end
  File.write(File.join(root, "#{path}.json"), "#{JSON.generate(result)}\n")
  header = begin
    if source_tokens
      Postscript::Source::AstBuilder.build(source_tokens).header.to_h.transform_values do |value|
        case value
        when Array then value.map { |coordinate| [coordinate].pack('G').unpack1('H*') }
        when String then value.bytes
        when Hash then value.keys.sort.map(&:bytes)
        when Integer then value.to_s
        else value
        end
      end
    end
  rescue Postscript::SyntaxError => e
    { syntax_error: e.message }
  end
  "#{path}\t#{JSON.generate(header)}"
end
File.write(File.join(root, 'dsc_headers.tsv'), "#{headers.join("\n")}\n")
puts "Generated #{paths.length} Ruby goldens at #{revision}"
