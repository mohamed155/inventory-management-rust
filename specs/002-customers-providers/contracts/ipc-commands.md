# Contract: Customer and Provider Commands (002)

This contract adds 12 commands to spec 1's
[contract](../../001-tauri-foundation/contracts/ipc-commands.md), and follows its conventions:

- Adapter methods keep the old `window.electronAPI` names and signatures (FR-019).
- Each resolves `IpcResponse<T>` with `T` as listed below.
- A failure rejects with `BackendError { code, message }`.
- Dates cross as ISO-8601 strings, and the services turn them into `Date`.

Each command is registered in three places (`collect_commands!`, `AppManifest` in `build.rs`,
`allow-<command>` in `capabilities/main.json`). `tests/commands_acl.rs` checks that.

## Shapes

```ts
type Customer = {
  id: string; firstname: string; lastname: string;
  phone: string | null; address: string | null; inventoryId: string;
  createdAt: string; updatedAt: string;            // ISO strings on the wire
};
type Provider = {
  id: string; name: string;
  phone: string | null; address: string | null; inventoryId: string;
  createdAt: string; updatedAt: string;
};

type SortDirection = 'asc' | 'desc';

type CustomerListParams = {                        // closed: unknown fields are rejected
  page: number;                                    // ≥ 1
  sort?: 'firstname' | 'lastname' | 'phone' | 'address' | null;
  direction?: SortDirection | null;                // ignored without sort
  filter: {
    firstname?: string | null; lastname?: string | null;
    phone?: string | null; address?: string | null;     // each a "contains" match
  };
};
type ProviderListParams = {
  page: number;
  sort?: 'name' | 'phone' | 'address' | null;
  direction?: SortDirection | null;
  filter: { name?: string | null; phone?: string | null; address?: string | null };
};

type CustomerInput = {                             // create and update
  firstname: string; lastname: string;
  phone?: string | null; address?: string | null;
};
type ProviderInput = { name: string; phone?: string | null; address?: string | null };

type Page<T> = { data: T[]; total: number };
```

## Customers

| Adapter method (unchanged signature) | Command | Ok result | Error codes |
|--------------------------------------|---------|-----------|-------------|
| `getAllCustomersPaginated(inventoryId, params)` | `get_customers_paginated(inventory_id, params: CustomerListParams)` | `Page<Customer>` | `INTERNAL` (page < 1), `DATABASE` |
| `getAllCustomers(inventoryId)` | `get_customers(inventory_id)` | `{ id, firstname, lastname }[]` | `DATABASE` |
| `getCustomerById(id)` | `get_customer_by_id(id)` | `Customer \| null` | `DATABASE` |
| `createCustomer(inventoryId, customer)` | `create_customer(inventory_id, input: CustomerInput)` | `Customer` | `PHONE_CONFLICT`, `NOT_FOUND` (inventory), `DATABASE` |
| `updateCustomer(id, customer)` | `update_customer(id, input: CustomerInput)` | `Customer` | `PHONE_CONFLICT`, `NOT_FOUND`, `DATABASE` |
| `deleteCustomer(id)` | `delete_customer(id)` | `Customer` (the deleted row) | `CUSTOMER_HAS_SALES`, `NOT_FOUND`, `DATABASE` |

## Providers

| Adapter method | Command | Ok result | Error codes |
|----------------|---------|-----------|-------------|
| `getAllProvidersPaginated(inventoryId, params)` | `get_providers_paginated(inventory_id, params: ProviderListParams)` | `Page<Provider>` | `INTERNAL`, `DATABASE` |
| `getAllProviders(inventoryId)` | `get_providers(inventory_id)` | `{ id, name }[]` | `DATABASE` |
| `getProviderById(id)` | `get_provider_by_id(id)` | `Provider \| null` | `DATABASE` |
| `createProvider(inventoryId, provider)` | `create_provider(inventory_id, input: ProviderInput)` | `Provider` | `PHONE_CONFLICT`, `NOT_FOUND`, `DATABASE` |
| `updateProvider(id, provider)` | `update_provider(id, input: ProviderInput)` | `Provider` | `PHONE_CONFLICT`, `NOT_FOUND`, `DATABASE` |
| `deleteProvider(id)` | `delete_provider(id)` | `Provider` | `PROVIDER_HAS_PURCHASES`, `NOT_FOUND`, `DATABASE` |

`DB_BUSY` can also come from any command, as in spec 1.

## Services mapping (`src/services/customers.ts`, `providers.ts`)

The pages keep calling the services with `DataParams` (`page`, `orderProperty`, `orderDirection`,
`filter` as `{ <column>: { contains: string } | undefined }`). The service builds the closed params:

- `sort` = `orderProperty` when it is one of the allowed columns; otherwise none.
- `direction` = `orderDirection`.
- `filter.<column>` = `filter.<column>.contains` when present and not empty.

The services hydrate dates on `Customer`/`Provider` results, and on `data` for the paged lists.

## New error codes

| Code | en | ar | Shown by |
|------|----|----|----------|
| `PHONE_CONFLICT` | This phone number is already registered *(existing key)* | existing | Dialog's phone field, through `isPhoneConflictError` (unchanged pages) |
| `CUSTOMER_HAS_SALES` | Cannot delete a customer who has sales *(new)* | لا يمكن حذف عميل لديه مبيعات | Customers page toast after delete (D1) |
| `PROVIDER_HAS_PURCHASES` | Cannot delete a provider who has purchases *(new)* | لا يمكن حذف مورد لديه مشتريات | Providers page toast after delete (D1) |

`NOT_FOUND` reuses "Record not found" (spec 1).
