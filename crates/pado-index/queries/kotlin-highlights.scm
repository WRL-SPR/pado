; How Kotlin is coloured. The tree-sitter-kotlin-ng grammar ships no highlights query, so this one
; is Pado's own, written from the grammar's node types. Later patterns win over earlier ones on the
; same piece of code, so the general ones come first.

(identifier) @variable

((identifier) @constant.builtin
  (#match? @constant.builtin "^(true|false|null)$"))

((identifier) @constant
  (#match? @constant "^[A-Z][A-Z0-9_]+$"))

(user_type (identifier) @type)
(class_declaration name: (identifier) @type)
(object_declaration name: (identifier) @type)
(type_alias type: (identifier) @type)
(enum_entry (identifier) @constant)
(type_parameter (identifier) @type)

(function_declaration name: (identifier) @function)
(call_expression (identifier) @function)
(call_expression (navigation_expression (identifier) @function .))
(navigation_expression (identifier) @property .)
(class_parameter (identifier) @property)
(parameter (identifier) @variable.parameter)

(package_header (qualified_identifier) @module)
(import (qualified_identifier) @module)

(annotation) @attribute
(file_annotation) @attribute
(label) @label

(this_expression) @variable.builtin
(super_expression) @variable.builtin

[
  (class_modifier)
  (member_modifier)
  (function_modifier)
  (property_modifier)
  (visibility_modifier)
  (inheritance_modifier)
  (parameter_modifier)
  (platform_modifier)
  (variance_modifier)
  (reification_modifier)
] @keyword

[
  "as" "as?" "by" "catch" "class" "companion" "constructor" "do" "else" "enum" "finally" "for"
  "fun" "get" "if" "import" "in" "!in" "init" "interface" "is" "!is" "object" "package" "return"
  "return@" "set" "super@" "this@" "throw" "try" "typealias" "val" "var" "vararg" "when" "where"
  "while" "dynamic" "field" "file" "param" "property" "receiver" "setparam" "delegate"
] @keyword

[
  (string_literal)
  (multiline_string_literal)
  (character_literal)
] @string

(escape_sequence) @string.escape
(interpolation ["$" "${" "}"] @punctuation.special)

[
  (number_literal)
  (float_literal)
] @number

[
  (line_comment)
  (block_comment)
  (shebang)
] @comment

[
  "!" "!!" "!=" "!==" "%" "%=" "&&" "*" "*=" "+" "++" "+=" "-" "--" "-=" "->" ".." "..<" "/" "/="
  "<" "<=" "=" "==" "===" ">" ">=" "?:" "||" "::" "?."
] @operator

["(" ")" "[" "]" "{" "}"] @punctuation.bracket
["," "." ":" ";"] @punctuation.delimiter
