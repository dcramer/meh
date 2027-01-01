FROM node:24-slim
WORKDIR /app
COPY package.json package-lock.json .npmrc ./
RUN npm ci --omit=dev --ignore-scripts
COPY src ./src
COPY public ./public
COPY vercel.json ./
ENV PORT=8788
ENV ADDRESS=0.0.0.0
ENV DATA_FOLDER=/data
EXPOSE 8788
CMD ["node", "src/node_server.ts"]
