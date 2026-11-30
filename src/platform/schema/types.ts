export type SchemaFieldType = 'string' | 'number' | 'integer' | 'boolean' | 'text' | 'int' | 'money' | 'bool'

export interface SchemaProperty {
  type?: SchemaFieldType
  title?: string
  description?: string
  minimum?: number
  maximum?: number
  default?: unknown
}

export interface JsonSchemaObject {
  type?: string
  properties?: Record<string, SchemaProperty>
  required?: string[]
}

export interface CustomFieldDef {
  package_id?: string
  entity: string
  name: string
  label: string
  type: string
  required?: boolean
}

export function customFieldsToSchema(fields: CustomFieldDef[]): JsonSchemaObject {
  const properties: Record<string, SchemaProperty> = {}
  const required: string[] = []
  for (const field of fields) {
    const type =
      field.type === 'int' || field.type === 'money'
        ? 'integer'
        : field.type === 'bool'
          ? 'boolean'
          : 'string'
    properties[field.name] = {
      type,
      title: field.label,
    }
    if (field.required) required.push(field.name)
  }
  return { type: 'object', properties, required }
}
