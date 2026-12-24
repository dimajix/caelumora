# Issue 724: who calls whom

The calls between the factory, the service `components` and the kernel once steps 3b and 4 of
issue [724](../issues/724-the-components-into-a-service-of-their-own.md) are done, as agreed with
the maintainer on 2026-12-24. Branch `issue-724-components-service`.

- `caelumora-factory` knows how a configuration is planned, checked and built: `ComponentPlan`,
  `ComponentRegistry`, `Graph`, the trait `Bundles`.
- `caelumora-components` knows where the bundles come from and whose credentials hold:
  `ComponentBuilder`, `StoredBundles`, `BuildContext`.
- `caelumora-kernel` knows which kinds there are and in whose name is built: `Acting`, `Kernel`,
  `KernelBuilder`.

The calls made in the name of a context are marked; the others read only the registry and the
configuration.

## At start: the builder binds the registry the kernel provides

The kernel uses the `ComponentBuilder`, so the microkernel makes the service `components` first. The
binding orders nothing: its slot is filled once the kernel is made.

```mermaid
sequenceDiagram
    participant MK as Microkernel
    participant C as service components
    participant K as service kernel (KernelBuilder)
    participant B as Binding<ComponentRegistry>
    MK->>C: made(wiring)
    C->>MK: get Persistence, Policies, SecretManager
    C->>MK: binding::<ComponentRegistry>(), empty
    C-->>MK: ComponentBuilder, Lifecycle<ComponentBundle>
    MK->>K: made(wiring)
    K->>MK: get::<ComponentBuilder>(), Lifecycle<ComponentBundle>
    K->>K: register the kinds, build()
    K-->>MK: Kernel, ComponentRegistry
    MK->>B: fills the slot with the ComponentRegistry
```

## Building: planned in the factory, bundles and credentials in the context's name

How the kernel builds the components of an agent (`ActorKinds::build`). Nothing is built and no
secret read before `Graph::build`; the graph builds each component when it is asked for.

```mermaid
sequenceDiagram
    participant K as Kernel (ActorKinds::build)
    participant A as Acting
    participant CB as ComponentBuilder
    participant SB as StoredBundles
    participant S as store of bundles
    participant P as ComponentPlan
    participant R as ComponentRegistry
    participant SM as SecretManager
    participant G as Graph
    K->>A: build_context(services)
    A-->>K: BuildContext { ctx, services + Acting }
    K->>CB: build(config, asked, &context)
    CB->>R: kinds.get(), else NoKinds
    CB->>P: ComponentPlan::new(registry, config, defaults, asked, &StoredBundles { ctx })
    P->>R: defaults_of, kind, on_default
    P->>SB: bundle_for(ref)
    rect rgba(224, 17, 95, 0.15)
        Note over SB,S: in the context's name
        SB->>S: find_by_name(ctx, name)
    end
    SB-->>P: the bundle's ComponentConfig
    P->>R: singles, check_params, closure
    P-->>CB: ComponentPlan, checked
    CB->>R: kind(..).extracted::<RemoteEndpoint>(params)
    rect rgba(224, 17, 95, 0.15)
        Note over CB,SM: in the context's name
        CB->>SM: for_context(ctx), require_usable
    end
    CB->>G: Graph::build(registry, services, plan)
    G->>R: dispatch, when asked for
    G-->>K: ComponentContainer
```

## Writing: the same steps without building

Whoever writes a configuration, such as the components of a channel (`procedure/channel.rs`), is
checked in their own name: the check of the credentials that decides (issue
[321](../issues/321-channel-components-in-the-owners-name.md)). A caller of
`Graph::build` without the builder loses only the early failure: in use, `bearer_token` asks the
`SecretManager` anyway.

```mermaid
sequenceDiagram
    participant K as Kernel (procedure/channel.rs)
    participant CB as ComponentBuilder
    participant SB as StoredBundles
    participant P as ComponentPlan
    participant SM as SecretManager
    K->>CB: require_acceptable(config, asked, the writer's ctx)
    CB->>P: ComponentPlan::new(registry, config, -, asked, &StoredBundles { ctx })
    rect rgba(224, 17, 95, 0.15)
        Note over P,SB: in the writer's name
        P->>SB: bundle_for(ref), find_by_name
        SB-->>P: the bundle's ComponentConfig
    end
    P-->>CB: ComponentPlan, checked
    rect rgba(224, 17, 95, 0.15)
        Note over CB,SM: in the writer's name
        CB->>SM: for_context(ctx), require_usable
    end
    CB-->>K: Ok(()), nothing built
```
