# frozen_string_literal: true

# Run with BUNDLE_GEMFILE=scripts/ruby_tokens.gemfile bundle exec ruby scripts/ruby_serialize_vectors.rb
require 'bundler/setup'
require 'postscript'
require 'json'
require 'yaml'

root = File.expand_path('../crates/eikogram-postscript-core/tests/fixtures', __dir__)
revision = Gem.loaded_specs.fetch('postscript').source.revision
abort 'Serializer pin differs from token parity pin' unless revision == YAML.safe_load_file(
  File.join(root, 'upstream.yml')
).fetch('commit')

literals = Postscript::Model::Literals
serializer = Postscript::Serializer.new(Postscript::Model::Program.new, eps: false, creator: '')
vectors = []
numbers = [0.0, -0.0, 1.0, -42.0, 1.5, 1.23445, 1.23445.next_float, 1.03125, 1.09375, 9.99999,
           0.009949999999999992,
           0.00005, -0.00005, 0.00001, -0.00001, 1e20, 1e100, Float::MAX, Float::MIN,
           Float::INFINITY, -Float::INFINITY, Float::NAN]
numbers.each do |number|
  vectors << ['float', number.to_s, Postscript::FormatNumber.call(number)]
rescue ArgumentError => e
  vectors << ['float_error', number.to_s, e.message]
end
[0, -42, 9_007_199_254_740_993, 10**38].each do |number|
  vectors << ['integer', number.to_s, Postscript::FormatNumber.call(number)]
end

emit = lambda do |kind, value, literal|
  output = ''.b
  serializer.emit_inline(literal, output)
  vectors << [kind, value.unpack1('H*'), output.unpack1('H*')]
end
['', 'a(b)\c', "line\ncarriage\rtab\t", 'é雪', (0..255).to_a.pack('C*')].each do |value|
  emit.call('string', value, literals::StringLiteral.new(value))
end
['', 'aBc', '00FF01'].each { |value| emit.call('hex', value, literals::HexLiteral.new(value)) }
['', 'foo', '123', 'a\b', '雪'].each do |value|
  [true, false].each do |literal|
    emit.call(literal ? 'literal_name' : 'name', value, literals::Name.new(value, literal: literal))
  end
end

# One compact JSON array per row, so Cargo can read the vectors without a new dependency.
File.write(File.join(root, 'serialize.json'), [
  '{',
  "  \"postscript_sha\": #{JSON.generate(revision)},",
  '  "vectors": [',
  vectors.map { |vector| "    #{JSON.generate(vector)}" }.join(",\n"),
  '  ]',
  '}',
  ''
].join("\n"))
puts "Generated #{vectors.length} serialization vectors at #{revision}"
